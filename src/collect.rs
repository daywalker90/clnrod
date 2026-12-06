use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Error, anyhow};
use bitreq::Proxy;
use cln_plugin::Plugin;
use cln_rpc::{
    ClnRpc,
    model::{
        requests::{ListchannelsRequest, ListnodesRequest, ListpeerchannelsRequest, PingRequest},
        responses::ListnodesNodesAddressesType,
    },
    primitives::{Amount, ChannelState, PublicKey},
};
use serde_json::{Value, json};
use tokio::time::{self, timeout};

use crate::{
    abuse::should_notify,
    notify::notify,
    structs::{
        AmbossResponse,
        ChannelFlags,
        NotifyVerbosity,
        OneMl,
        OpeningInfo,
        PeerData,
        PeerDataCache,
        PeerInfo,
        PluginState,
    },
    util::median,
};

pub const CACHE_TTL: u64 = 3_600;
pub const MAX_CACHE_ENTRIES: usize = 1_000;
// BOLT 1: num_pong_bytes >= 65532 instructs the peer not to reply with a pong.
pub const MAX_PING_LENGTH: u16 = 65_531;

async fn get_oneml_data(
    pubkey: PublicKey,
    network: String,
    oneml_lock: Arc<tokio::sync::Mutex<Option<Instant>>>,
    proxy: Option<Proxy>,
) -> Result<OneMl, Error> {
    let mut last_api_call = oneml_lock.lock().await;
    log::debug!("oneml_data: start");

    if let Some(last) = *last_api_call {
        if let Some(remaining) = Duration::from_millis(1000).checked_sub(last.elapsed()) {
            time::sleep(remaining).await;
        }
    }

    let oneml_network_url = match network {
        name if name.eq_ignore_ascii_case("bitcoin") || name.eq_ignore_ascii_case("regtest") => {
            format!("https://1ml.com/node/{pubkey}/json")
        }
        name if name.eq_ignore_ascii_case("testnet") => {
            format!("https://1ml.com/testnet/node/{pubkey}/json")
        }
        _ => return Err(anyhow!("network not supported for 1ML: {network}")),
    };

    let mut request = bitreq::get(oneml_network_url).with_timeout(Duration::from_secs(30));
    if let Some(prx) = proxy {
        request = request.with_proxy(prx);
    }

    let response = request.send_async().await?;

    *last_api_call = Some(Instant::now());
    log::debug!("oneml_data: done");

    if response.status_code == 200 {
        let json: Value = response.json()?;
        log::debug!("oneml response: {json:#?}");
        if let Some(noderank) = json.get("noderank").filter(|v| !v.is_null()) {
            let one_ml_ranks: OneMl = serde_json::from_value(noderank.clone())?;
            Ok(one_ml_ranks)
        } else {
            Ok(OneMl {
                capacity: None,
                channelcount: None,
                age: None,
                growth: None,
                availability: None,
            })
        }
    } else if response.status_code == 404 {
        log::debug!("oneml_data: node not found (404)");
        Ok(OneMl {
            capacity: None,
            channelcount: None,
            age: None,
            growth: None,
            availability: None,
        })
    } else {
        log::debug!(
            "oneml_data: bad API response, status:{}",
            response.status_code
        );
        Err(anyhow!(
            "1ML: bad API response, status:{}",
            response.status_code
        ))
    }
}

async fn get_amboss_data(
    pubkey: PublicKey,
    network: String,
    amboss_lock: Arc<tokio::sync::Mutex<Option<Instant>>>,
    proxy: Option<Proxy>,
) -> Result<AmbossResponse, Error> {
    let mut last_api_call = amboss_lock.lock().await;
    log::debug!("amboss_data: start");

    let query = "query ExampleQuery($pubkey: String!) {
        getNode(pubkey: $pubkey) {
          graph_info {
            metrics {
              capacity_rank
              channels_rank
            }
          }
          socials {
            info {
              email
              linkedin
              nostr
              telegram
              twitter
              website
            }
            lightning_labs {
              terminal_web {
                position
              }
            }
          }
        }
      }
      ";

    // cost ist 673 with recovery of 500 -> roughly 1400ms
    if let Some(last) = *last_api_call {
        if let Some(remaining) = Duration::from_millis(1400).checked_sub(last.elapsed()) {
            time::sleep(remaining).await;
        }
    }

    let response = match network {
        name if name.eq_ignore_ascii_case("bitcoin") || name.eq_ignore_ascii_case("regtest") => {
            let mut request = bitreq::post("https://api.amboss.space/graphql")
                .with_header("Content-Type", "application/json")
                .with_json(&json!({"query":query, "variables":{"pubkey":pubkey.to_string()}}))?
                .with_timeout(Duration::from_secs(30));
            if let Some(prx) = proxy {
                request = request.with_proxy(prx);
            }
            request.send_async().await?
        }
        _ => return Err(anyhow!("network not supported for Amboss: {network}")),
    };

    *last_api_call = Some(Instant::now());
    log::debug!("amboss_data: done");

    if response.status_code == 200 {
        let json_response: serde_json::Value = response.json()?;
        log::debug!("amboss response: {json_response:#?}");
        let amboss_response: AmbossResponse = serde_json::from_value(json_response)?;

        Ok(amboss_response)
    } else {
        Err(anyhow!(
            "Amboss: bad API response, status:{}",
            response.status_code
        ))
    }
}

async fn get_gossip_data(rpc_path: PathBuf, pubkey: PublicKey) -> Result<PeerInfo, Error> {
    log::debug!("gossip_data: start");
    let mut list_node_rpc = ClnRpc::new(&rpc_path).await?;

    let list_node_task = tokio::spawn(async move {
        list_node_rpc
            .call_typed(&ListnodesRequest { id: Some(pubkey) })
            .await
    });

    let mut list_channels_rpc = ClnRpc::new(&rpc_path).await?;
    let list_channels_task = tokio::spawn(async move {
        list_channels_rpc
            .call_typed(&ListchannelsRequest {
                short_channel_id: None,
                source: Some(pubkey),
                destination: None,
            })
            .await
    });

    let list_nodes = list_node_task.await??.nodes;
    let list_node = if let Some(node) = list_nodes.first() {
        log::debug!("{node:?}");
        node
    } else {
        return Err(anyhow!("no node found for {pubkey}"));
    };
    let list_channels = list_channels_task.await??.channels;

    let peerinfo = PeerInfo {
        pubkey,
        channel_count: Some(list_channels.len() as u64),
        node_capacity_sat: Some(
            list_channels
                .iter()
                .map(|c| c.amount_msat.msat() / 1000)
                .sum(),
        ),
        has_clearnet: Some(list_node.addresses.as_ref().is_some_and(|a| {
            a.iter().any(|t| {
                t.item_type == ListnodesNodesAddressesType::DNS
                    || t.item_type == ListnodesNodesAddressesType::IPV4
                    || t.item_type == ListnodesNodesAddressesType::IPV6
            })
        })),
        has_tor: Some(list_node.addresses.as_ref().is_some_and(|a| {
            a.iter().any(|t| {
                t.item_type == ListnodesNodesAddressesType::TORV2
                    || t.item_type == ListnodesNodesAddressesType::TORV3
            })
        })),
        anchor_support: if let Some(features) = &list_node.features {
            Some(check_feature(features, vec![22, 23])?)
        } else {
            Some(false)
        },
    };
    log::debug!("gossip_data: done");
    Ok(peerinfo)
}

async fn get_peer_data(
    rpc_path: &PathBuf,
    pubkey: PublicKey,
    their_funding_msat: Amount,
    channel_flags: ChannelFlags,
) -> Result<OpeningInfo, Error> {
    let mut list_peers_rpc = ClnRpc::new(rpc_path).await?;

    let list_peers = list_peers_rpc
        .call_typed(&ListpeerchannelsRequest {
            id: Some(pubkey),
            short_channel_id: None,
            channel_id: None,
        })
        .await?
        .channels;

    let mut multi_channel_count = 1;
    for peer in list_peers {
        if peer.state == ChannelState::CHANNELD_NORMAL
            || peer.state == ChannelState::CHANNELD_AWAITING_LOCKIN
            || peer.state == ChannelState::CHANNELD_AWAITING_SPLICE
            || peer.state == ChannelState::DUALOPEND_AWAITING_LOCKIN
            || peer.state == ChannelState::DUALOPEND_OPEN_COMMITTED
            || peer.state == ChannelState::DUALOPEND_OPEN_COMMIT_READY
            || peer.state == ChannelState::DUALOPEND_OPEN_INIT
            || peer.state == ChannelState::OPENINGD
        {
            multi_channel_count += 1;
        }
    }
    log::debug!(
        "multi_channel_count: {} their_funding_msat: {}",
        multi_channel_count,
        their_funding_msat.msat()
    );

    Ok(OpeningInfo {
        their_funding_sat: their_funding_msat.msat() / 1000,
        multi_channel_count,
        channel_flags,
    })
}

#[allow(clippy::too_many_lines)]
pub async fn collect_data(
    plugin: &Plugin<PluginState>,
    pubkey: PublicKey,
    their_funding_msat: Amount,
    channel_flags: ChannelFlags,
    custom_rule: &str,
    ping_length: u16,
    from_testrule: bool,
) -> Result<PeerData, Error> {
    log::debug!("collect_data: start");

    let rpc_path =
        Path::new(&plugin.configuration().lightning_dir).join(plugin.configuration().rpc_file);

    let peerinfo = PeerInfo {
        pubkey,
        channel_count: None,
        node_capacity_sat: None,
        has_clearnet: None,
        has_tor: None,
        anchor_support: None,
    };

    let openinginfo = if custom_rule
        .to_ascii_lowercase()
        .contains("cln_multi_channel_count")
    {
        get_peer_data(&rpc_path, pubkey, their_funding_msat, channel_flags).await?
    } else {
        OpeningInfo {
            their_funding_sat: their_funding_msat.msat() / 1000,
            multi_channel_count: 1,
            channel_flags,
        }
    };

    let mut peer_data = PeerData {
        ping: None,
        peerinfo,
        openinginfo,
        oneml_data: None,
        amboss_data: None,
    };

    let mut cache_hit = false;

    if !from_testrule {
        let cache_guard = plugin.state().peerdata_cache.lock();
        let unix_now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Some(cache) = cache_guard.get(&pubkey) {
            if unix_now_s.saturating_sub(cache.age) <= CACHE_TTL {
                log::debug!("collect_data: cache hit");
                cache_hit = true;
                peer_data.ping = cache.peer_data.ping;
                peer_data.peerinfo = cache.peer_data.peerinfo;
                peer_data.oneml_data = cache.peer_data.oneml_data;
                peer_data
                    .amboss_data
                    .clone_from(&cache.peer_data.amboss_data);
            }
        }
    }

    let network = plugin.configuration().network;

    log::debug!("collect_data: custom_rule: {custom_rule}");
    let ping_task = if !cache_hit && custom_rule.to_ascii_lowercase().contains("ping") {
        let plugin_ping = plugin.clone();
        Some(tokio::spawn(async move {
            ln_ping(plugin_ping, pubkey, 3, ping_length).await
        }))
    } else {
        None
    };

    let gossip_task = if cache_hit {
        None
    } else {
        Some(tokio::spawn(async move {
            get_gossip_data(rpc_path, pubkey).await
        }))
    };

    let amboss_task = if !cache_hit && custom_rule.to_ascii_lowercase().contains("amboss_") {
        let network_amboss = network.clone();
        let amboss_lock = plugin.state().amboss_lock.clone();
        let amboss_proxy = plugin.state().config.lock().proxy.clone();
        Some(tokio::spawn(async move {
            let mut attempts = 1;
            loop {
                let result = get_amboss_data(
                    pubkey,
                    network_amboss.clone(),
                    amboss_lock.clone(),
                    amboss_proxy.clone(),
                )
                .await;
                if result.is_ok() || attempts >= 3 {
                    break result;
                }
                time::sleep(Duration::from_secs(attempts * 2)).await;
                attempts += 1;
            }
        }))
    } else {
        None
    };

    let oneml_task = if !cache_hit && custom_rule.to_ascii_lowercase().contains("oneml_") {
        let oneml_lock = plugin.state().oneml_lock.clone();
        let oneml_proxy = plugin.state().config.lock().proxy.clone();
        Some(tokio::spawn(async move {
            let mut attempts = 1;
            loop {
                let result = get_oneml_data(
                    pubkey,
                    network.clone(),
                    oneml_lock.clone(),
                    oneml_proxy.clone(),
                )
                .await;
                if result.is_ok() || attempts >= 3 {
                    break result;
                }
                time::sleep(Duration::from_secs(attempts * 2)).await;
                attempts += 1;
            }
        }))
    } else {
        None
    };

    if let Some(p) = ping_task {
        let pings = p.await??;
        peer_data.ping = Some(median(&pings));
    }
    log::debug!("collect_data: ping: {:#?}", peer_data.ping);

    if let Some(gdata) = gossip_task {
        match gdata.await {
            Ok(Ok(info)) => peer_data.peerinfo = info,
            Ok(Err(e)) => {
                if rule_uses_gossip(custom_rule) {
                    return Err(e);
                }
                log::debug!("collect_data: peer not in gossip graph: {e}");
                peer_data.peerinfo.channel_count = Some(0);
            }
            Err(e) => return Err(e.into()),
        }
    }
    log::debug!("collect_data: peerinfo: {:#?}", peer_data.peerinfo);

    if let Some(ad) = amboss_task {
        peer_data.amboss_data = Some(ad.await??.data);
    }
    log::debug!("collect_data: amboss_data: {:#?}", peer_data.amboss_data);

    if let Some(ml) = oneml_task {
        peer_data.oneml_data = Some(ml.await??);
    }
    log::debug!("collect_data: oneml_data: {:#?}", peer_data.oneml_data);

    if !from_testrule && !cache_hit {
        let mut cache = plugin.state().peerdata_cache.lock();
        let unix_now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        cache.insert(
            pubkey,
            PeerDataCache {
                peer_data: peer_data.clone(),
                age: unix_now_s,
            },
        );
        if cache.len() > MAX_CACHE_ENTRIES {
            if let Some(oldest_key) = cache.iter().min_by_key(|(_, v)| v.age).map(|(k, _)| *k) {
                cache.remove(&oldest_key);
            }
        }
    }
    log::debug!("collect_data: done");
    Ok(peer_data)
}

fn check_feature(hex: &str, check_bits: Vec<u16>) -> Result<bool, Error> {
    let mut bits = Vec::new();
    for hex_char in hex.chars() {
        let binary_string = match hex_char.to_digit(16) {
            Some(n) => format!("{n:04b}"),
            None => {
                return Err(anyhow!("Invalid hexadecimal character: {hex_char}"));
            }
        };
        for bit in binary_string.chars() {
            bits.push(bit == '1');
        }
    }
    // debug!("binary: {:?}", bits);
    let mut result = false;
    for bit in check_bits {
        let index = bits.len().checked_sub(1 + bit as usize);
        match index.and_then(|i| bits.get(i)) {
            Some(&b) => {
                log::debug!("found bit {bit}: {b}");
                result = result || b;
            }
            None => {
                continue;
            }
        }
    }
    Ok(result)
}

pub async fn ln_ping(
    plugin: Plugin<PluginState>,
    pubkey: PublicKey,
    count: u64,
    ping_length: u16,
) -> Result<Vec<u16>, Error> {
    let timeout_ms = 5000;
    let rpc_path =
        Path::new(&plugin.configuration().lightning_dir).join(plugin.configuration().rpc_file);
    let mut rpc = ClnRpc::new(rpc_path).await?;
    let mut results = Vec::new();
    let mut c = 0;
    while c < count {
        c += 1;
        let now = Instant::now();
        let timeout_result = match timeout(
            Duration::from_millis(u64::from(timeout_ms)),
            rpc.call_typed(&PingRequest {
                len: Some(ping_length),
                pongbytes: Some(ping_length),
                id: pubkey,
            }),
        )
        .await
        {
            Ok(o) => o,
            Err(e) => {
                results.push(timeout_ms);
                notify(
                    &plugin,
                    "Clnrod ping TIMEOUT.",
                    &format!(
                        "Pinging {pubkey} {c}/{count} times with {ping_length} bytes TIMED OUT: {e}\
                        \n Please check if the `lightning-cli ping` command is stuck for your \
                        node and requires a restart of CLN"
                    ),
                    Some(pubkey),
                    None,
                    NotifyVerbosity::Error,
                    should_notify(&plugin.state().abuse_cache, pubkey),
                )
                .await;
                break;
            }
        };
        let ping_response = match timeout_result {
            Ok(o) => o,
            Err(e) => {
                results.push(timeout_ms);
                log::warn!("Ping error: {e}");
                if c < count {
                    time::sleep(Duration::from_millis(250)).await;
                }
                continue;
            }
        };
        if ping_response.totlen < ping_length {
            log::info!("Did not receive the full length ping back");
        }
        let ping = u16::try_from(now.elapsed().as_millis())?;
        log::info!("Pinged {pubkey} {c}/{count} times with {ping_length} bytes in {ping}ms");
        results.push(ping);
        if c < count {
            time::sleep(Duration::from_millis(250)).await;
        }
    }

    results.sort_unstable();
    if results.is_empty() {
        return Err(anyhow!("got no ping values"));
    }
    Ok(results)
}

fn rule_uses_gossip(custom_rule: &str) -> bool {
    let lower = custom_rule.to_ascii_lowercase();
    [
        "cln_node_capacity_sat",
        "cln_channel_count",
        "cln_has_clearnet",
        "cln_has_tor",
        "cln_anchor_support",
    ]
    .iter()
    .any(|var| lower.contains(var))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rule_uses_gossip_excludes_multi_channel_count() {
        assert!(!rule_uses_gossip(
            "their_funding_sat >= 1000000 && cln_multi_channel_count <= 1"
        ));
        assert!(!rule_uses_gossip("CLN_MULTI_CHANNEL_COUNT == 1"));
    }

    #[test]
    fn test_rule_uses_gossip_detects_gossip_variables() {
        for var in [
            "cln_node_capacity_sat",
            "cln_channel_count",
            "cln_has_clearnet",
            "cln_has_tor",
            "cln_anchor_support",
            "CLN_CHANNEL_COUNT",
        ] {
            assert!(rule_uses_gossip(&format!("{var} >= 1")));
        }
    }

    #[test]
    fn test_check_feature_preserves_prior_match_when_later_bit_out_of_bounds() {
        // 0x04 -> binary 0100 (bit 2 is set, bit 100 is out of bounds).
        assert!(check_feature("04", vec![2, 100]).unwrap());
        assert!(check_feature("04", vec![100, 2]).unwrap());
        assert!(!check_feature("04", vec![1, 100]).unwrap());
    }
}
