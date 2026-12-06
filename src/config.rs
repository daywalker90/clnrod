use std::{collections::HashSet, path::Path, str::FromStr, sync::Arc};

use anyhow::{Context, Error, anyhow};
use cln_plugin::{ConfiguredPlugin, Plugin, options};
use cln_rpc::{RpcError, primitives::PublicKey};
use lettre::message::Mailbox;
use parking_lot::Mutex;
use serde_json::json;
use tokio::{
    fs::{self, File},
    io::{AsyncBufReadExt, BufReader},
};

use crate::{
    OPT_BLOCK_MODE,
    OPT_CUSTOM_RULE,
    OPT_DENY_MESSAGE,
    OPT_EMAIL_FROM,
    OPT_EMAIL_TO,
    OPT_LEAK_REASON,
    OPT_NOTIFY_VERBOSITY,
    OPT_PING_LENGTH,
    OPT_SMTP_PASSWORD,
    OPT_SMTP_PORT,
    OPT_SMTP_SERVER,
    OPT_SMTP_USERNAME,
    PLUGIN_NAME,
    PluginState,
    collect::MAX_PING_LENGTH,
    parser::parse_rule,
    structs::{BlockMode, Config, NotifyVerbosity},
};

pub async fn read_config(
    lightning_dir: String,
    plugin: &ConfiguredPlugin<PluginState, tokio::io::Stdin, tokio::io::Stdout>,
    state: &PluginState,
) -> Result<(), Error> {
    get_startup_options(plugin, state)?;

    let plugin_dir = Path::new(&lightning_dir).join(PLUGIN_NAME);
    let block_mode = BlockMode::from_str(
        plugin
            .option_str(OPT_BLOCK_MODE)
            .unwrap()
            .unwrap()
            .as_str()
            .unwrap(),
    )?;

    read_pubkey_list(state.pubkey_list.clone(), &plugin_dir, block_mode).await?;
    read_zeroconf_list(state.zero_conf_list.clone(), &plugin_dir).await?;

    let mut config = state.config.lock();
    activate_mail(&mut config);

    Ok(())
}

async fn load_pubkey_list(
    plugin_dir: &Path,
    block_mode: &BlockMode,
) -> Result<HashSet<PublicKey>, Error> {
    let file_path = match block_mode {
        BlockMode::Allow => plugin_dir.join("allowlist.txt"),
        BlockMode::Deny => plugin_dir.join("denylist.txt"),
    };

    fs::create_dir_all(&plugin_dir).await?;
    if !file_path.exists() {
        let _ = File::create(&file_path).await?;
    }

    let mut new_pubkey_list = HashSet::new();
    let block_file = File::open(file_path).await?;
    let file_reader = BufReader::new(block_file);
    let mut file_lines = file_reader.lines();
    while let Some(line) = file_lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        new_pubkey_list.insert(PublicKey::from_str(line)?);
    }

    Ok(new_pubkey_list)
}

fn replace_pubkey_list(
    pubkey_list: &mut HashSet<PublicKey>,
    new_pubkey_list: HashSet<PublicKey>,
) -> (usize, usize) {
    let removed = pubkey_list.difference(&new_pubkey_list).count();
    log::info!("Reload: Removed {removed} peers");

    let added = new_pubkey_list.difference(pubkey_list).count();
    log::info!("Reload: Added {added} peers");

    *pubkey_list = new_pubkey_list;
    (removed, added)
}

pub async fn read_pubkey_list(
    pubkey_list: Arc<Mutex<HashSet<PublicKey>>>,
    plugin_dir: &Path,
    block_mode: BlockMode,
) -> Result<(usize, usize), Error> {
    let new_pubkey_list = load_pubkey_list(plugin_dir, &block_mode).await?;
    let mut pubkey_list = pubkey_list.lock();
    Ok(replace_pubkey_list(&mut pubkey_list, new_pubkey_list))
}

pub async fn read_zeroconf_list(
    zero_conf_list: Arc<Mutex<HashSet<PublicKey>>>,
    plugin_dir: &Path,
) -> Result<(usize, usize), Error> {
    let file_path = plugin_dir.join("zeroconflist.txt");

    fs::create_dir_all(&plugin_dir).await?;
    if !file_path.exists() {
        let _ = File::create(&file_path).await?;
    }

    let mut new_zero_conf_list = HashSet::new();
    let block_file = File::open(file_path).await?;
    let file_reader = BufReader::new(block_file);
    let mut file_lines = file_reader.lines();
    while let Some(line) = file_lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        new_zero_conf_list.insert(PublicKey::from_str(line)?);
    }

    let mut zero_conf_list = zero_conf_list.lock();

    let removed = zero_conf_list.difference(&new_zero_conf_list).count();
    log::info!("Reload: Removed {removed} zeroconf peers");

    let added = new_zero_conf_list.difference(&zero_conf_list).count();
    log::info!("Reload: Added {added} zeroconf peers");

    *zero_conf_list = new_zero_conf_list;
    Ok((removed, added))
}

fn get_startup_options(
    plugin: &ConfiguredPlugin<PluginState, tokio::io::Stdin, tokio::io::Stdout>,
    state: &PluginState,
) -> Result<(), Error> {
    let mut config = state.config.lock();
    if let Some(bm) = plugin.option_str(OPT_BLOCK_MODE)? {
        check_option(&mut config, OPT_BLOCK_MODE, &bm)?;
    }
    if let Some(dm) = plugin.option_str(OPT_DENY_MESSAGE)? {
        check_option(&mut config, OPT_DENY_MESSAGE, &dm)?;
    }
    if let Some(lr) = plugin.option_str(OPT_LEAK_REASON)? {
        check_option(&mut config, OPT_LEAK_REASON, &lr)?;
    }
    if let Some(cr) = plugin.option_str(OPT_CUSTOM_RULE)? {
        check_option(&mut config, OPT_CUSTOM_RULE, &cr)?;
    }
    if let Some(pl) = plugin.option_str(OPT_PING_LENGTH)? {
        check_option(&mut config, OPT_PING_LENGTH, &pl)?;
    }
    if let Some(smtp_user) = plugin.option_str(OPT_SMTP_USERNAME)? {
        check_option(&mut config, OPT_SMTP_USERNAME, &smtp_user)?;
    }
    if let Some(smtp_pw) = plugin.option_str(OPT_SMTP_PASSWORD)? {
        check_option(&mut config, OPT_SMTP_PASSWORD, &smtp_pw)?;
    }
    if let Some(smtp_server) = plugin.option_str(OPT_SMTP_SERVER)? {
        check_option(&mut config, OPT_SMTP_SERVER, &smtp_server)?;
    }
    if let Some(smtp_port) = plugin.option_str(OPT_SMTP_PORT)? {
        check_option(&mut config, OPT_SMTP_PORT, &smtp_port)?;
    }
    if let Some(email_from) = plugin.option_str(OPT_EMAIL_FROM)? {
        check_option(&mut config, OPT_EMAIL_FROM, &email_from)?;
    }
    if let Some(email_to) = plugin.option_str(OPT_EMAIL_TO)? {
        check_option(&mut config, OPT_EMAIL_TO, &email_to)?;
    }
    if let Some(nv) = plugin.option_str(OPT_NOTIFY_VERBOSITY)? {
        check_option(&mut config, OPT_NOTIFY_VERBOSITY, &nv)?;
    }

    log::info!("all options valid!");

    Ok(())
}

fn check_option(config: &mut Config, name: &str, value: &options::Value) -> Result<(), Error> {
    match name {
        n if n.eq(OPT_BLOCK_MODE) => {
            config.block_mode = BlockMode::from_str(value.as_str().unwrap())?;
        }
        n if n.eq(OPT_DENY_MESSAGE) => {
            let deny_message = value.as_str().unwrap().to_string();
            if deny_message.is_empty() {
                return Err(anyhow!("{OPT_DENY_MESSAGE} must not be empty!"));
            }
            config.deny_message = deny_message;
        }
        n if n.eq(OPT_LEAK_REASON) => {
            config.leak_reason = match value {
                options::Value::String(s) => s.parse()?,
                options::Value::Boolean(b) => *b,
                _ => return Err(anyhow!("{OPT_LEAK_REASON} must be a boolean")),
            }
        }
        n if n.eq(OPT_CUSTOM_RULE) => {
            let cr_str = value.as_str().unwrap();
            if !cr_str.is_empty() {
                parse_rule(cr_str)?;
            }
            config.custom_rule = cr_str.to_string();
        }
        n if n.eq(OPT_PING_LENGTH) => {
            let ping_length = u16::try_from(value.as_i64().unwrap())
                .context(format!("{OPT_PING_LENGTH} out of valid range"))?;
            if ping_length == 0 {
                return Err(anyhow!("{OPT_PING_LENGTH} must be greater than 0"));
            }
            if ping_length > MAX_PING_LENGTH {
                return Err(anyhow!(
                    "{OPT_PING_LENGTH} out of valid range (max {MAX_PING_LENGTH})"
                ));
            }
            config.ping_length = ping_length;
        }
        n if n.eq(OPT_SMTP_USERNAME) => config.smtp_username = value.as_str().unwrap().to_string(),
        n if n.eq(OPT_SMTP_PASSWORD) => config.smtp_password = value.as_str().unwrap().to_string(),
        n if n.eq(OPT_SMTP_SERVER) => config.smtp_server = value.as_str().unwrap().to_string(),
        n if n.eq(OPT_SMTP_PORT) => {
            config.smtp_port = u16::try_from(value.as_i64().unwrap())
                .context(format!("{OPT_SMTP_PORT} out of valid range"))?;
        }
        n if n.eq(OPT_EMAIL_FROM) => {
            config.email_from = Some(Mailbox::from_str(value.as_str().unwrap())?);
        }
        n if n.eq(OPT_EMAIL_TO) => {
            config.email_to = Some(Mailbox::from_str(value.as_str().unwrap())?);
        }
        n if n.eq(OPT_NOTIFY_VERBOSITY) => {
            config.notify_verbosity = NotifyVerbosity::from_str(value.as_str().unwrap())?;
        }
        _ => return Err(anyhow!("Unknown option: {name}")),
    }
    Ok(())
}

fn parse_option(name: &str, value: &serde_json::Value) -> Result<options::Value, Error> {
    match name {
        n if n.eq(OPT_BLOCK_MODE) => {
            if let Some(bm_str) = value.as_str() {
                BlockMode::from_str(bm_str)?;
                Ok(options::Value::String(bm_str.to_string()))
            } else {
                Err(anyhow!("{OPT_BLOCK_MODE} is not a string!"))
            }
        }
        n if n.eq(OPT_NOTIFY_VERBOSITY) => {
            if let Some(nv_str) = value.as_str() {
                NotifyVerbosity::from_str(nv_str)?;
                Ok(options::Value::String(nv_str.to_string()))
            } else {
                Err(anyhow!("{OPT_NOTIFY_VERBOSITY} is not a string!"))
            }
        }
        n if n.eq(OPT_CUSTOM_RULE) => {
            if let Some(cr_str) = value.as_str() {
                if !cr_str.is_empty() {
                    parse_rule(cr_str)?;
                }
                Ok(options::Value::String(cr_str.to_string()))
            } else {
                Err(anyhow!("{OPT_CUSTOM_RULE} is not a string!"))
            }
        }
        n if n.eq(OPT_SMTP_PORT) | n.eq(OPT_PING_LENGTH) => {
            if let Some(n_i64) = value.as_i64() {
                return Ok(options::Value::Integer(n_i64));
            } else if let Some(n_str) = value.as_str() {
                if let Ok(n_neg_i64) = n_str.parse::<i64>() {
                    return Ok(options::Value::Integer(n_neg_i64));
                }
            }
            Err(anyhow!("{name} is not a valid integer!"))
        }
        n if n.eq(OPT_LEAK_REASON) => match value {
            serde_json::Value::String(s) => Ok(options::Value::Boolean(s.parse()?)),
            serde_json::Value::Bool(b) => Ok(options::Value::Boolean(*b)),
            _ => Err(anyhow!("{name} must be a boolean")),
        },
        _ => {
            if value.is_string() {
                Ok(options::Value::String(value.as_str().unwrap().to_string()))
            } else {
                Err(anyhow!("{name} is not a string!"))
            }
        }
    }
}

pub async fn setconfig_callback(
    plugin: Plugin<PluginState>,
    args: serde_json::Value,
) -> Result<serde_json::Value, Error> {
    let name = args
        .get("config")
        .ok_or_else(|| anyhow!("Bad CLN object. No option name found!"))?
        .as_str()
        .ok_or_else(|| anyhow!("Bad CLN object. Option name not a string!"))?;
    let value = args
        .get("val")
        .ok_or_else(|| anyhow!("Bad CLN object. No value found for option: {name}"))?;

    let opt_value = parse_option(name, value).map_err(|e| {
        anyhow!(json!(RpcError {
            code: Some(-32602),
            message: e.to_string(),
            data: None
        }))
    })?;

    if name.eq(OPT_BLOCK_MODE) {
        let new_blockmode = BlockMode::from_str(opt_value.as_str().unwrap()).map_err(|e| {
            anyhow!(json!(RpcError {
                code: Some(-32602),
                message: e.to_string(),
                data: None
            }))
        })?;
        let _list_guard = plugin.state().list_lock.lock().await;
        let old_blockmode = plugin.state().config.lock().block_mode.clone();
        if old_blockmode != new_blockmode {
            let plugin_dir = Path::new(&plugin.configuration().lightning_dir).join(PLUGIN_NAME);
            let new_list = load_pubkey_list(&plugin_dir, &new_blockmode).await?;
            let mut config = plugin.state().config.lock();
            let mut pubkey_list = plugin.state().pubkey_list.lock();
            config.block_mode = new_blockmode;
            replace_pubkey_list(&mut pubkey_list, new_list);
        }
    } else {
        let mut config = plugin.state().config.lock();
        check_option(&mut config, name, &opt_value).map_err(|e| {
            anyhow!(json!(RpcError {
                code: Some(-32602),
                message: e.to_string(),
                data: None
            }))
        })?;

        activate_mail(&mut config);
    }

    if name.eq(OPT_CUSTOM_RULE) {
        plugin.state().peerdata_cache.lock().clear();
    }

    plugin.set_option_str(name, opt_value).map_err(|e| {
        anyhow!(json!(RpcError {
            code: Some(-32602),
            message: e.to_string(),
            data: None
        }))
    })?;

    Ok(json!({}))
}

fn activate_mail(config: &mut Config) {
    if !config.smtp_username.is_empty()
        && !config.smtp_password.is_empty()
        && !config.smtp_server.is_empty()
        && config.smtp_port > 0
        && config.email_from.is_some()
        && config.email_to.is_some()
    {
        log::info!("Will try to send notifications via email");
        config.send_mail = true;
    } else {
        log::info!("Insufficient config for email notifications. Will not send emails");
        config.send_mail = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_activate_mail_disables_when_config_cleared() {
        let mut config = Config::new();
        config.smtp_username = "user".to_string();
        config.smtp_password = "secret".to_string();
        config.smtp_server = "smtp.example.com".to_string();
        config.smtp_port = 587;
        config.email_from = Some(Mailbox::from_str("from@example.com").unwrap());
        config.email_to = Some(Mailbox::from_str("to@example.com").unwrap());

        activate_mail(&mut config);
        assert!(config.send_mail);

        config.smtp_port = 0;
        activate_mail(&mut config);
        assert!(!config.send_mail);

        config.smtp_port = 587;
        activate_mail(&mut config);
        assert!(config.send_mail);

        config.smtp_password.clear();
        activate_mail(&mut config);
        assert!(!config.send_mail);
    }

    #[test]
    fn test_custom_rule_can_be_cleared() {
        let mut config = Config::new();
        let val = parse_option(OPT_CUSTOM_RULE, &json!("public == true")).unwrap();
        check_option(&mut config, OPT_CUSTOM_RULE, &val).unwrap();
        assert_eq!(config.custom_rule, "public == true");

        let empty = parse_option(OPT_CUSTOM_RULE, &json!("")).unwrap();
        check_option(&mut config, OPT_CUSTOM_RULE, &empty).unwrap();
        assert!(config.custom_rule.is_empty());
    }

    #[tokio::test]
    async fn test_list_files_trim_whitespace() {
        let dir = std::env::temp_dir().join(format!("clnrod_test_trim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir).await;
        fs::create_dir_all(&dir).await.unwrap();

        let pk = "0380ef0209ff1b46c38a37cd40f613d1dae3eba481a909459d6c1434a0e56e5d8c";
        let content = format!("   \n  # comment  \r\n\t// comment\n  {pk}  \r\n");
        fs::write(dir.join("allowlist.txt"), &content)
            .await
            .unwrap();
        fs::write(dir.join("zeroconflist.txt"), &content)
            .await
            .unwrap();

        let expected = PublicKey::from_str(pk).unwrap();
        let allow = load_pubkey_list(&dir, &BlockMode::Allow).await.unwrap();
        assert_eq!(allow.len(), 1);
        assert!(allow.contains(&expected));

        let zc = Arc::new(Mutex::new(HashSet::new()));
        let (removed, added) = read_zeroconf_list(zc.clone(), &dir).await.unwrap();
        assert_eq!((removed, added), (0, 1));
        assert!(zc.lock().contains(&expected));

        let _ = fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn test_ping_length_respects_bolt1_max() {
        let mut config = Config::new();
        assert!(
            check_option(
                &mut config,
                OPT_PING_LENGTH,
                &options::Value::Integer(i64::from(MAX_PING_LENGTH)),
            )
            .is_ok()
        );
        assert_eq!(config.ping_length, MAX_PING_LENGTH);
        assert!(
            check_option(
                &mut config,
                OPT_PING_LENGTH,
                &options::Value::Integer(i64::from(MAX_PING_LENGTH) + 1),
            )
            .is_err()
        );
        assert!(check_option(&mut config, OPT_PING_LENGTH, &options::Value::Integer(0)).is_err());
    }
}
