#[cfg(test)]
use std::{println as warn, println as debug}; // Workaround to use prinltn! for logging in tests.

use anyhow::{Error, anyhow};
#[cfg(not(test))]
use log::{debug, warn}; // Use log crate when building application
use pest::{
    Parser,
    iterators::{Pair, Pairs},
};

use crate::{
    Rule,
    RulesParser,
    structs::{ClnrodParser, PeerData},
};

pub fn parse_rule(rule: &str) -> Result<Pairs<'_, Rule>, Error> {
    match RulesParser::parse(Rule::rule, rule) {
        Ok(mut pairs) => {
            if pairs.as_str().trim() != rule.trim() {
                warn!(
                    "Rule invalid! Issue is somewhere here: {}",
                    rule.replace(pairs.as_str(), ""),
                );
                debug!("rule:{} pairs:{}", rule, pairs.as_str());
                return Err(anyhow!(
                    "Rule invalid! Issue is somewhere here: {}",
                    rule.replace(pairs.as_str(), ""),
                ));
            }
            let inner = pairs.next().unwrap().into_inner();
            validate_integers(inner.clone())?;
            Ok(inner)
        }
        Err(e) => {
            warn!("Error parsing custom_rule: {e}");
            Err(anyhow!("Error parsing custom_rule: {e}"))
        }
    }
}

fn validate_integers(pairs: Pairs<'_, Rule>) -> Result<(), Error> {
    for pair in pairs {
        if pair.as_rule() == Rule::INTEGER {
            pair.as_str().parse::<u64>().map_err(|_| {
                anyhow!(
                    "Integer out of range, must be <= u64::MAX: {}",
                    pair.as_str()
                )
            })?;
        } else {
            validate_integers(pair.into_inner())?;
        }
    }
    Ok(())
}

pub fn evaluate_rule(
    parser: &ClnrodParser,
    rule: Pairs<Rule>,
    variables: &PeerData,
) -> Result<(bool, Option<String>), Error> {
    parser
        .pratt_parser
        .map_primary(|primary| match primary.as_rule() {
            Rule::comparison_expr => {
                let mut inner_pairs = primary.into_inner();
                debug!(
                    "parseCOMP: {} LEN: {}",
                    inner_pairs.as_str(),
                    inner_pairs.len()
                );
                if inner_pairs.len() == 1 {
                    // brackets detected
                    Ok(evaluate_rule(parser, inner_pairs, variables)?)
                } else {
                    let left = inner_pairs.next().unwrap();
                    let operator = inner_pairs.next().unwrap();
                    let right = inner_pairs.next().unwrap();
                    Ok(evaluate_comparison(&left, &right, &operator, variables)?)
                }
            }
            Rule::expr => Ok(evaluate_rule(parser, primary.into_inner(), variables)?),
            other => Err(anyhow!(
                "Expected a comparison expression, got instead: `{other:?}`"
            )),
        })
        .map_infix(|lhs, op, rhs| match op.as_rule() {
            Rule::or => {
                let (left_res, lreas) = lhs?;
                let (right_res, rreas) = rhs?;
                let result = left_res || right_res;

                if result {
                    Ok((result, None))
                } else {
                    Ok((
                        result,
                        Some(format!("{}, {}", lreas.unwrap(), rreas.unwrap())),
                    ))
                }
            }
            Rule::and => {
                let (left_res, lreas) = lhs?;
                let (right_res, rreas) = rhs?;
                let result = left_res && right_res;
                if result {
                    Ok((result, None))
                } else if !left_res && !right_res {
                    Ok((
                        result,
                        Some(format!("{}, {}", lreas.unwrap(), rreas.unwrap())),
                    ))
                } else if !left_res && right_res {
                    Ok((result, Some(lreas.unwrap())))
                } else {
                    Ok((result, Some(rreas.unwrap())))
                }
            }
            other => Err(anyhow!(
                "Unexpected boolean operator, got instead: `{other:?}`"
            )),
        })
        .parse(rule)
}

fn evaluate_comparison(
    left: &Pair<Rule>,
    right: &Pair<Rule>,
    operator: &Pair<Rule>,
    variables: &PeerData,
) -> Result<(bool, Option<String>), Error> {
    let left_value = evaluate_value(left, variables)?;
    let right_value = evaluate_value(right, variables)?;

    let result = match operator.as_rule() {
        Rule::equal => left_value == right_value,
        Rule::unequal => left_value != right_value,
        Rule::greater => left_value > right_value,
        Rule::lesser => left_value < right_value,
        Rule::gte => left_value >= right_value,
        Rule::lte => left_value <= right_value,
        e => return Err(anyhow!("unknown comparison operator: {e:?}")),
    };

    let rej_match = format!("{} {} {}", left.as_str(), operator.as_str(), right_value);

    debug!("Compared: {rej_match} Result: {result}");

    if result {
        Ok((result, None))
    } else {
        Ok((result, Some(format!("{rej_match} -> actual: {left_value}"))))
    }
}

#[allow(clippy::too_many_lines)]
fn evaluate_value(pair: &Pair<Rule>, variables: &PeerData) -> Result<u64, Error> {
    match pair.as_rule() {
        Rule::INTEGER => Ok(pair.as_str().parse::<u64>().unwrap()),
        Rule::VARIABLE => match pair.as_str() {
            p if p.eq_ignore_ascii_case("their_funding_sat") => {
                Ok(variables.openinginfo.their_funding_sat)
            }
            p if p.eq_ignore_ascii_case("cln_node_capacity_sat") => variables
                .peerinfo
                .node_capacity_sat
                .ok_or_else(|| anyhow!("missing cln_node_capacity_sat")),
            p if p.eq_ignore_ascii_case("cln_channel_count") => variables
                .peerinfo
                .channel_count
                .ok_or_else(|| anyhow!("missing cln_channel_count")),
            p if p.eq_ignore_ascii_case("cln_multi_channel_count") => {
                Ok(variables.openinginfo.multi_channel_count)
            }
            p if p.eq_ignore_ascii_case("cln_has_clearnet") => variables
                .peerinfo
                .has_clearnet
                .map(u64::from)
                .ok_or_else(|| anyhow!("missing cln_has_clearnet")),
            p if p.eq_ignore_ascii_case("cln_has_tor") => variables
                .peerinfo
                .has_tor
                .map(u64::from)
                .ok_or_else(|| anyhow!("missing cln_has_tor")),
            p if p.eq_ignore_ascii_case("cln_anchor_support") => variables
                .peerinfo
                .anchor_support
                .map(u64::from)
                .ok_or_else(|| anyhow!("missing cln_anchor_support")),
            p if p.eq_ignore_ascii_case("public") => {
                Ok(u64::from(variables.openinginfo.channel_flags.public))
            }
            p if p.eq_ignore_ascii_case("ping") => variables
                .ping
                .map(u64::from)
                .ok_or_else(|| anyhow!("missing ping")),
            p if p.eq_ignore_ascii_case("oneml_capacity") => Ok(variables
                .oneml_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing oneml_data"))?
                .capacity
                .unwrap_or(u64::MAX)),
            p if p.eq_ignore_ascii_case("oneml_channelcount") => Ok(variables
                .oneml_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing oneml_data"))?
                .channelcount
                .unwrap_or(u64::MAX)),
            p if p.eq_ignore_ascii_case("oneml_age") => Ok(variables
                .oneml_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing oneml_data"))?
                .age
                .unwrap_or(u64::MAX)),
            p if p.eq_ignore_ascii_case("oneml_growth") => Ok(variables
                .oneml_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing oneml_data"))?
                .growth
                .unwrap_or(u64::MAX)),
            p if p.eq_ignore_ascii_case("oneml_availability") => Ok(variables
                .oneml_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing oneml_data"))?
                .availability
                .unwrap_or(u64::MAX)),
            p if p.eq_ignore_ascii_case("amboss_capacity_rank") => Ok(variables
                .amboss_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing amboss_data"))?
                .get_node
                .as_ref()
                .and_then(|n| n.graph_info.as_ref())
                .and_then(|g| g.metrics.as_ref())
                .map_or(u64::MAX, |m| m.capacity_rank)),
            p if p.eq_ignore_ascii_case("amboss_channels_rank") => Ok(variables
                .amboss_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing amboss_data"))?
                .get_node
                .as_ref()
                .and_then(|n| n.graph_info.as_ref())
                .and_then(|g| g.metrics.as_ref())
                .map_or(u64::MAX, |m| m.channels_rank)),
            p if p.eq_ignore_ascii_case("amboss_has_email") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.email.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_has_linkedin") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.linkedin.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_has_nostr") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.nostr.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_has_telegram") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.telegram.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_has_twitter") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.twitter.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_has_website") => Ok(u64::from(
                variables
                    .amboss_data
                    .as_ref()
                    .ok_or_else(|| anyhow!("missing amboss_data"))?
                    .get_node
                    .as_ref()
                    .and_then(|n| n.socials.as_ref())
                    .and_then(|s| s.info.as_ref())
                    .is_some_and(|i| i.website.is_some()),
            )),
            p if p.eq_ignore_ascii_case("amboss_terminal_web_rank") => Ok(variables
                .amboss_data
                .as_ref()
                .ok_or_else(|| anyhow!("missing amboss_data"))?
                .get_node
                .as_ref()
                .and_then(|n| n.socials.as_ref())
                .and_then(|s| s.lightning_labs.as_ref())
                .and_then(|l| l.terminal_web.as_ref())
                .map_or(u64::MAX, |t| t.position)),
            _ => Err(anyhow!("Invalid variable name: {}", pair.as_str())),
        },
        Rule::BOOLEAN => match pair.as_str() {
            v if v.eq_ignore_ascii_case("true") => Ok(1),
            v if v.eq_ignore_ascii_case("false") => Ok(0),
            e => Err(anyhow!("Invalid Boolean atomic: {e}")),
        },
        Rule::value => {
            let mut inner_pairs = pair.clone().into_inner();
            let inner = inner_pairs.next().unwrap();
            evaluate_value(&inner, variables)
        }
        e => Err(anyhow!("Unexpected rule:{e:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_rule_rejects_oversized_integer() {
        let result = parse_rule("their_funding_sat > 18446744073709551616");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("out of range"));
    }

    #[test]
    fn test_parse_rule_accepts_u64_max() {
        assert!(parse_rule("their_funding_sat > 18446744073709551615").is_ok());
    }

    #[test]
    fn test_parse_rule_accepts_normal_rule() {
        assert!(parse_rule("public == true && their_funding_sat > 100000").is_ok());
    }

    #[test]
    fn test_parse_rule_accepts_surrounding_whitespace_and_crlf() {
        assert!(parse_rule(" public == true").is_ok());
        assert!(parse_rule("public == true ").is_ok());
        assert!(parse_rule(" \t public == true\r\n && their_funding_sat > 100000 \r\n").is_ok());
    }

    #[test]
    fn test_evaluate_rule_missing_data_returns_error() {
        use std::str::FromStr;

        use cln_rpc::primitives::PublicKey;

        use crate::structs::{ChannelFlags, OpeningInfo, PeerInfo};

        let pk = PublicKey::from_str(
            "0380ef0209ff1b46c38a37cd40f613d1dae3eba481a909459d6c1434a0e56e5d8c",
        )
        .unwrap();
        let data = PeerData {
            ping: None,
            peerinfo: PeerInfo {
                pubkey: pk,
                channel_count: None,
                node_capacity_sat: None,
                has_clearnet: None,
                has_tor: None,
                anchor_support: None,
            },
            openinginfo: OpeningInfo {
                their_funding_sat: 100_000,
                multi_channel_count: 1,
                channel_flags: ChannelFlags { public: true },
            },
            oneml_data: None,
            amboss_data: None,
        };
        let parser = ClnrodParser::new();
        for rule in [
            "ping < 100",
            "cln_node_capacity_sat > 0",
            "oneml_capacity < 100",
            "amboss_capacity_rank < 100",
        ] {
            let pairs = parse_rule(rule).unwrap();
            assert!(evaluate_rule(&parser, pairs, &data).is_err());
        }
    }

    #[test]
    fn test_unknown_amboss_and_oneml_node_uses_worst_case_values() {
        use std::str::FromStr;

        use cln_rpc::primitives::PublicKey;
        use serde_json::json;

        use crate::structs::{
            AmbossResponse,
            ChannelFlags,
            OneMl,
            OpeningInfo,
            PeerDataCache,
            PeerInfo,
        };

        let amboss: AmbossResponse =
            serde_json::from_value(json!({"data": {"getNode": null}})).unwrap();
        let pk = PublicKey::from_str(
            "0380ef0209ff1b46c38a37cd40f613d1dae3eba481a909459d6c1434a0e56e5d8c",
        )
        .unwrap();
        let data = PeerData {
            ping: None,
            peerinfo: PeerInfo {
                pubkey: pk,
                channel_count: Some(0),
                node_capacity_sat: None,
                has_clearnet: None,
                has_tor: None,
                anchor_support: None,
            },
            openinginfo: OpeningInfo {
                their_funding_sat: 100_000,
                multi_channel_count: 1,
                channel_flags: ChannelFlags { public: true },
            },
            oneml_data: Some(OneMl {
                capacity: None,
                channelcount: None,
                age: None,
                growth: None,
                availability: None,
            }),
            amboss_data: Some(amboss.data),
        };

        let rendered = PeerDataCache {
            peer_data: data.clone(),
            age: 0,
        }
        .to_string();
        assert!(rendered.contains("Amboss does not have any data for this node!"));

        let parser = ClnrodParser::new();
        let (ok, _) = evaluate_rule(
            &parser,
            parse_rule("amboss_capacity_rank < 1000").unwrap(),
            &data,
        )
        .unwrap();
        assert!(!ok);
        let (ok, _) = evaluate_rule(
            &parser,
            parse_rule("amboss_has_email == false && amboss_terminal_web_rank > 1000").unwrap(),
            &data,
        )
        .unwrap();
        assert!(ok);
        let (ok, _) =
            evaluate_rule(&parser, parse_rule("oneml_capacity < 1000").unwrap(), &data).unwrap();
        assert!(!ok);
    }
}
