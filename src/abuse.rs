#[cfg(test)]
use std::str::FromStr;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use cln_rpc::primitives::PublicKey;
use parking_lot::Mutex;

use crate::structs::AbuseEntry;

pub const ABUSE_THRESHOLD: u32 = 3;
// Gossip can be empty/lacking right after node startup, which would make every
// peer look like it has no announcement/channels. Keep the throttle window
// short so a false positive can only lock a peer out briefly, while a heavy
// spammer that keeps retrying is still blocked.
pub const ABUSE_WINDOW_SECS: u64 = 2 * 60 * 60;
// Notifications (emails) about an abuser are sent at most once per interval,
// no matter how often they retry. Entries are kept this long so the cooldown
// survives across throttle windows.
pub const ABUSE_NOTIFY_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const MAX_ABUSE_ENTRIES: usize = 1_000;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn check_abuse(cache: &Arc<Mutex<HashMap<PublicKey, AbuseEntry>>>, pubkey: PublicKey) -> bool {
    let cache = cache.lock();
    match cache.get(&pubkey) {
        Some(entry) => {
            if now().saturating_sub(entry.last_try) > ABUSE_WINDOW_SECS {
                false
            } else {
                entry.tries >= ABUSE_THRESHOLD
            }
        }
        None => false,
    }
}

pub fn record_abuse(cache: &Arc<Mutex<HashMap<PublicKey, AbuseEntry>>>, pubkey: PublicKey) {
    let mut cache = cache.lock();
    let unix_now_s = now();
    match cache.get_mut(&pubkey) {
        Some(entry) => {
            if unix_now_s.saturating_sub(entry.last_try) > ABUSE_WINDOW_SECS {
                // New throttle window: start counting again, keep the
                // notification cooldown from the previous window.
                entry.tries = 1;
                entry.last_try = unix_now_s;
            } else {
                entry.tries = entry.tries.saturating_add(1);
                entry.last_try = unix_now_s;
            }
        }
        None => {
            cache.insert(
                pubkey,
                AbuseEntry {
                    tries: 1,
                    last_try: unix_now_s,
                    last_notified: 0,
                },
            );
        }
    }
    evict_oldest(&mut cache);
}

fn evict_oldest(cache: &mut HashMap<PublicKey, AbuseEntry>) {
    if cache.len() > MAX_ABUSE_ENTRIES {
        if let Some(oldest_key) = cache
            .iter()
            .min_by_key(|(_, v)| v.last_try.max(v.last_notified))
            .map(|(k, _)| *k)
        {
            cache.remove(&oldest_key);
        }
    }
}

pub fn clear_abuse(cache: &Arc<Mutex<HashMap<PublicKey, AbuseEntry>>>, pubkey: PublicKey) {
    cache.lock().remove(&pubkey);
}

#[allow(clippy::doc_markdown)]
/// Whether a notification (email) may be sent about this peer. Every peer,
/// abuser or not, is notified at most once per ABUSE_NOTIFY_INTERVAL_SECS.
/// Unknown peers are added to the cache so the cooldown also applies to
/// rejections that never went through the gossip-based abuse detection, for
/// example when no custom rule is configured.
pub fn should_notify(
    cache: &Arc<Mutex<HashMap<PublicKey, AbuseEntry>>>,
    pubkey: PublicKey,
) -> bool {
    let mut cache = cache.lock();
    let unix_now_s = now();
    if let Some(entry) = cache.get_mut(&pubkey) {
        if unix_now_s.saturating_sub(entry.last_notified) >= ABUSE_NOTIFY_INTERVAL_SECS {
            entry.last_notified = unix_now_s;
            true
        } else {
            false
        }
    } else {
        cache.insert(
            pubkey,
            AbuseEntry {
                tries: 0,
                last_try: unix_now_s,
                last_notified: unix_now_s,
            },
        );
        evict_oldest(&mut cache);
        true
    }
}

pub fn evict_abuse(cache: &Arc<Mutex<HashMap<PublicKey, AbuseEntry>>>) {
    let mut cache = cache.lock();
    let unix_now_s = now();
    cache.retain(|_, v| {
        unix_now_s.saturating_sub(v.last_try.max(v.last_notified)) <= ABUSE_NOTIFY_INTERVAL_SECS
    });
    while cache.len() > MAX_ABUSE_ENTRIES {
        evict_oldest(&mut cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_PUBKEY: &str = "0380ef0209ff1b46c38a37cd40f613d1dae3eba481a909459d6c1434a0e56e5d8c";

    fn test_cache() -> Arc<Mutex<HashMap<PublicKey, AbuseEntry>>> {
        Arc::new(Mutex::new(HashMap::new()))
    }

    fn test_pubkey() -> PublicKey {
        PublicKey::from_str(TEST_PUBKEY).unwrap()
    }

    #[test]
    fn test_throttle_after_three() {
        let cache = test_cache();
        let pk = test_pubkey();
        assert!(!check_abuse(&cache, pk));
        record_abuse(&cache, pk);
        record_abuse(&cache, pk);
        assert!(!check_abuse(&cache, pk));
        record_abuse(&cache, pk);
        assert!(check_abuse(&cache, pk));
    }

    #[test]
    fn test_throttle_window_expiry_resets_tries() {
        let cache = test_cache();
        let pk = test_pubkey();
        for _ in 0..3 {
            record_abuse(&cache, pk);
        }
        assert!(check_abuse(&cache, pk));

        // Simulate the throttle window expiring.
        {
            let mut c = cache.lock();
            c.get_mut(&pk).unwrap().last_try = now() - ABUSE_WINDOW_SECS - 1;
        }
        assert!(!check_abuse(&cache, pk));

        // The next record starts a fresh window with a single try.
        record_abuse(&cache, pk);
        let c = cache.lock();
        assert_eq!(c.get(&pk).unwrap().tries, 1);
    }

    #[test]
    fn test_notify_cooldown_24h() {
        let cache = test_cache();
        let pk = test_pubkey();
        // A peer that is not a known abuser is still throttled: the first
        // notification is allowed, further ones within the interval are not.
        assert!(should_notify(&cache, pk));
        assert!(!should_notify(&cache, pk));

        // Simulate 24h passing.
        {
            let mut c = cache.lock();
            c.get_mut(&pk).unwrap().last_notified = now() - ABUSE_NOTIFY_INTERVAL_SECS - 1;
        }
        assert!(should_notify(&cache, pk));
    }

    #[test]
    fn test_notify_cooldown_survives_window_reset() {
        let cache = test_cache();
        let pk = test_pubkey();
        record_abuse(&cache, pk);
        assert!(should_notify(&cache, pk));
        assert!(!should_notify(&cache, pk));

        // The throttle window expires and a new burst starts, but the
        // 24h notification cooldown is kept.
        {
            let mut c = cache.lock();
            c.get_mut(&pk).unwrap().last_try = now() - ABUSE_WINDOW_SECS - 1;
        }
        record_abuse(&cache, pk);
        assert!(!should_notify(&cache, pk));
    }

    #[test]
    fn test_notify_only_entry_does_not_abuse() {
        let cache = test_cache();
        let pk = test_pubkey();
        // Being notified once must not count as an abuse attempt.
        assert!(should_notify(&cache, pk));
        assert!(!check_abuse(&cache, pk));
        // Abuse tracking can still build up afterwards.
        for _ in 0..3 {
            record_abuse(&cache, pk);
        }
        assert!(check_abuse(&cache, pk));
    }

    #[test]
    fn test_clear_abuse_resets_notify() {
        let cache = test_cache();
        let pk = test_pubkey();
        record_abuse(&cache, pk);
        assert!(should_notify(&cache, pk));
        assert!(!should_notify(&cache, pk));
        clear_abuse(&cache, pk);
        assert!(should_notify(&cache, pk));
    }

    #[test]
    fn test_future_timestamps_do_not_underflow() {
        let cache = test_cache();
        let pk = test_pubkey();
        let future = now() + 3600;
        cache.lock().insert(
            pk,
            AbuseEntry {
                tries: ABUSE_THRESHOLD,
                last_try: future,
                last_notified: future,
            },
        );
        assert!(check_abuse(&cache, pk));
        assert!(!should_notify(&cache, pk));
        record_abuse(&cache, pk);
        assert_eq!(cache.lock().get(&pk).unwrap().tries, ABUSE_THRESHOLD + 1);
        evict_abuse(&cache);
        assert!(cache.lock().contains_key(&pk));
    }

    #[test]
    fn test_evict_oldest_uses_max_of_last_try_and_last_notified() {
        let mut cache = HashMap::new();
        let mut pks = Vec::with_capacity(MAX_ABUSE_ENTRIES + 1);
        let mut counter: u64 = 1;
        while pks.len() <= MAX_ABUSE_ENTRIES {
            let mut bytes = [0u8; 33];
            bytes[0] = 0x02;
            bytes[25..33].copy_from_slice(&counter.to_be_bytes());
            counter += 1;
            if let Ok(pk) = PublicKey::from_slice(&bytes) {
                pks.push(pk);
            }
        }

        // Entry with old last_try but very recent last_notified should be kept.
        let recent_notified = pks[0];
        cache.insert(
            recent_notified,
            AbuseEntry {
                tries: 0,
                last_try: 100,
                last_notified: 10_000,
            },
        );
        // Entry with newer last_try than recent_notified, but never notified, is actually older overall.
        let oldest_overall = pks[1];
        cache.insert(
            oldest_overall,
            AbuseEntry {
                tries: 1,
                last_try: 200,
                last_notified: 0,
            },
        );
        for (i, &pk) in pks.iter().enumerate().skip(2) {
            cache.insert(
                pk,
                AbuseEntry {
                    tries: 1,
                    last_try: 5_000 + i as u64,
                    last_notified: 0,
                },
            );
        }

        evict_oldest(&mut cache);
        assert_eq!(cache.len(), MAX_ABUSE_ENTRIES);
        assert!(cache.contains_key(&recent_notified));
        assert!(!cache.contains_key(&oldest_overall));
    }
}
