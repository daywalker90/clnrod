use anyhow::Error;
use cln_plugin::Plugin;
use cln_rpc::{
    hooks::{
        actions::{Openchannel2Action, Openchannel2Result, OpenchannelAction, OpenchannelResult},
        events::{Openchannel2Event, OpenchannelEvent},
    },
    primitives::{Amount, PublicKey},
};

use crate::{
    abuse::{ABUSE_THRESHOLD, check_abuse, clear_abuse, record_abuse, should_notify},
    collect::collect_data,
    notify::notify,
    parser::{evaluate_rule, parse_rule},
    structs::{
        BlockMode,
        ChannelFlags,
        ClnrodParser,
        Config,
        NotifyVerbosity,
        PeerData,
        PluginState,
    },
};

pub async fn openchannel_hook(
    plugin: Plugin<PluginState>,
    event: OpenchannelEvent,
) -> Result<OpenchannelAction, Error> {
    let zeroconf_channel = event.openchannel.channel_type.bits.contains(&50);

    match release_hook(
        plugin.clone(),
        event.openchannel.id,
        event.openchannel.funding_msat,
        parse_channel_flags(event.openchannel.channel_flags),
        zeroconf_channel,
    )
    .await
    {
        Ok(is_zeroconf_allowed) => {
            let mindepth = if zeroconf_channel && is_zeroconf_allowed {
                Some(0)
            } else {
                None
            };

            Ok(OpenchannelAction {
                close_to: None,
                error_message: None,
                mindepth,
                reserve: None,
                result: OpenchannelResult::CONTINUE,
            })
        }
        Err(e) => Ok(OpenchannelAction {
            close_to: None,
            error_message: Some(e),
            mindepth: None,
            reserve: None,
            result: OpenchannelResult::REJECT,
        }),
    }
}

pub async fn openchannel2_hook(
    plugin: Plugin<PluginState>,
    event: Openchannel2Event,
) -> Result<Openchannel2Action, Error> {
    match release_hook(
        plugin.clone(),
        event.openchannel2.id,
        event.openchannel2.their_funding_msat,
        parse_channel_flags(event.openchannel2.channel_flags),
        false,
    )
    .await
    {
        Ok(_o) => Ok(Openchannel2Action {
            channel_fee_max_base_msat: None,
            channel_fee_max_proportional_thousandths: None,
            close_to: None,
            error_message: None,
            funding_weight: None,
            lease_fee_base_msat: None,
            lease_fee_basis: None,
            result: Openchannel2Result::CONTINUE,
            our_funding_msat: None,
            psbt: None,
        }),
        Err(e) => Ok(Openchannel2Action {
            channel_fee_max_base_msat: None,
            channel_fee_max_proportional_thousandths: None,
            close_to: None,
            error_message: Some(e),
            funding_weight: None,
            lease_fee_base_msat: None,
            lease_fee_basis: None,
            result: Openchannel2Result::REJECT,
            our_funding_msat: None,
            psbt: None,
        }),
    }
}

#[allow(clippy::too_many_lines)]
async fn release_hook(
    plugin: Plugin<PluginState>,
    pubkey: PublicKey,
    their_funding_msat: Amount,
    channel_flags: ChannelFlags,
    zeroconf_channel: bool,
) -> Result<bool, String> {
    let (config, list_matched) = {
        let config = plugin.state().config.lock();
        let pubkey_list = plugin.state().pubkey_list.lock();
        (config.clone(), pubkey_list.contains(&pubkey))
    };
    let is_zeroconf_allowed = plugin.state().zero_conf_list.lock().contains(&pubkey);
    log::debug!(
        "release_hook: start, list_matched:{list_matched},\
         is_zeroconf_allowed:{is_zeroconf_allowed}"
    );

    let (allowed_custom, collected_data) = if !list_matched && !config.custom_rule.is_empty() {
        if !is_zeroconf_allowed && check_abuse(&plugin.state().abuse_cache, pubkey) {
            log::info!(
                "Clnrod channel rejected: {pubkey} throttled after {ABUSE_THRESHOLD} failed \
                attempts without announcement/channels"
            );
            return Err(create_reject_response(&config, "too many attempts"));
        }
        let data = match collect_data(
            &plugin,
            pubkey,
            their_funding_msat,
            channel_flags,
            &config.custom_rule,
            config.ping_length,
            false,
        )
        .await
        {
            Ok(da) => da,
            Err(e) => {
                if e.to_string().contains("no node found") {
                    record_abuse(&plugin.state().abuse_cache, pubkey);
                }
                notify(
                    &plugin,
                    "Clnrod channel rejected. COLLECT_DATA ERROR",
                    &e.to_string(),
                    Some(pubkey),
                    None,
                    NotifyVerbosity::Error,
                    should_notify(&plugin.state().abuse_cache, pubkey),
                )
                .await;
                return Err(create_reject_response(&config, "internal error"));
            }
        };
        let parser = ClnrodParser::new();
        match evaluate_rule(&parser, parse_rule(&config.custom_rule).unwrap(), &data) {
            Ok(o) => {
                if (!o.0 || (zeroconf_channel && !is_zeroconf_allowed))
                    && data.peerinfo.channel_count == Some(0)
                {
                    record_abuse(&plugin.state().abuse_cache, pubkey);
                }
                (Some(o), Some(data))
            }
            Err(e) => {
                if data.peerinfo.channel_count == Some(0) {
                    record_abuse(&plugin.state().abuse_cache, pubkey);
                }
                notify(
                    &plugin,
                    "Clnrod channel rejected. EVALUATE_RULE ERROR",
                    &e.to_string(),
                    Some(pubkey),
                    Some(&data),
                    NotifyVerbosity::Error,
                    should_notify(&plugin.state().abuse_cache, pubkey),
                )
                .await;
                return Err(create_reject_response(&config, "internal error"));
            }
        }
    } else {
        (None, None)
    };
    log::debug!("release_hook: done, allowed_custom:{allowed_custom:?}");
    match config.block_mode {
        BlockMode::Allow => {
            if list_matched {
                finalize_accept(
                    &plugin,
                    pubkey,
                    "On allowlist",
                    None,
                    zeroconf_channel,
                    is_zeroconf_allowed,
                )
                .await
            } else if let Some(cu) = allowed_custom {
                if cu.0 {
                    finalize_accept(
                        &plugin,
                        pubkey,
                        "Not on allowlist, but accepted by custom rule",
                        collected_data.as_ref(),
                        zeroconf_channel,
                        is_zeroconf_allowed,
                    )
                    .await
                } else {
                    let reject_reason = if let Some(rej_res) = cu.1 {
                        rej_res
                    } else {
                        "Reject reason not found".to_string()
                    };
                    notify(
                        &plugin,
                        "Clnrod channel rejected.",
                        &format!(
                            "Not on allowlist and not accepted by custom rule. \
                        Offending comparisons: `{reject_reason}`"
                        ),
                        Some(pubkey),
                        collected_data.as_ref(),
                        NotifyVerbosity::All,
                        should_notify(&plugin.state().abuse_cache, pubkey),
                    )
                    .await;
                    Err(create_reject_response(&config, &reject_reason))
                }
            } else {
                notify(
                    &plugin,
                    "Clnrod channel rejected.",
                    "Not on allowlist and no custom rule",
                    Some(pubkey),
                    None,
                    NotifyVerbosity::All,
                    should_notify(&plugin.state().abuse_cache, pubkey),
                )
                .await;
                Err(create_reject_response(&config, "not whitelisted"))
            }
        }
        BlockMode::Deny => {
            if list_matched {
                notify(
                    &plugin,
                    "Clnrod channel rejected.",
                    "On denylist",
                    Some(pubkey),
                    None,
                    NotifyVerbosity::All,
                    should_notify(&plugin.state().abuse_cache, pubkey),
                )
                .await;
                Err(create_reject_response(&config, "blacklisted"))
            } else if let Some(cu) = allowed_custom {
                if cu.0 {
                    finalize_accept(
                        &plugin,
                        pubkey,
                        "Not on denylist and accepted by custom rule",
                        collected_data.as_ref(),
                        zeroconf_channel,
                        is_zeroconf_allowed,
                    )
                    .await
                } else {
                    let reject_reason = if let Some(rej_res) = cu.1 {
                        rej_res
                    } else {
                        "Reject reason not found".to_string()
                    };
                    notify(
                        &plugin,
                        "Clnrod channel rejected.",
                        &format!(
                            "Not on denylist, but did not get accepted by custom rule. \
                        Offending comparisons: `{reject_reason}`"
                        ),
                        Some(pubkey),
                        collected_data.as_ref(),
                        NotifyVerbosity::All,
                        should_notify(&plugin.state().abuse_cache, pubkey),
                    )
                    .await;
                    Err(create_reject_response(&config, &reject_reason))
                }
            } else {
                finalize_accept(
                    &plugin,
                    pubkey,
                    "not on denylist and no custom rule",
                    None,
                    zeroconf_channel,
                    is_zeroconf_allowed,
                )
                .await
            }
        }
    }
}

async fn finalize_accept(
    plugin: &Plugin<PluginState>,
    pubkey: PublicKey,
    reason: &str,
    peer_data: Option<&PeerData>,
    zeroconf_channel: bool,
    is_zeroconf_allowed: bool,
) -> Result<bool, String> {
    if zeroconf_channel && !is_zeroconf_allowed {
        notify(
            plugin,
            "Clnrod channel rejected.",
            "Requested zeroconf, but not on zeroconflist",
            Some(pubkey),
            peer_data,
            NotifyVerbosity::All,
            should_notify(&plugin.state().abuse_cache, pubkey),
        )
        .await;
        return Ok(false);
    }
    notify(
        plugin,
        "Clnrod channel accepted.",
        reason,
        Some(pubkey),
        peer_data,
        NotifyVerbosity::Accepted,
        true,
    )
    .await;
    clear_abuse(&plugin.state().abuse_cache, pubkey);
    Ok(is_zeroconf_allowed)
}

fn parse_channel_flags(channel_flags: u8) -> ChannelFlags {
    let lsb = channel_flags & 1;
    let public = lsb == 1;
    ChannelFlags { public }
}

fn create_reject_response(config: &Config, reason: &str) -> String {
    if config.leak_reason {
        format!("{} Reason: {}", config.deny_message, reason)
    } else {
        config.deny_message.clone()
    }
}
