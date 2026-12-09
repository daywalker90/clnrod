use std::time::Duration;

use anyhow::anyhow;
use cln_plugin::{
    Builder,
    RpcMethodBuilder,
    options::{
        ConfigOption,
        DefaultBooleanConfigOption,
        DefaultIntegerConfigOption,
        DefaultStringConfigOption,
        IntegerConfigOption,
        StringConfigOption,
    },
};
use config::{read_config, setconfig_callback};
use hooks::{openchannel_hook, openchannel2_hook};
use pest_derive::Parser;
use rpc::{clnrod_reload, clnrod_testmail, clnrod_testping, clnrod_testrule};
use structs::PluginState;
use tokio::time;

use crate::{rpc::clnrod_managelists, util::get_proxy};

mod abuse;
mod collect;
mod config;
mod hooks;
mod notify;
mod parser;
mod rpc;
mod structs;
mod tasks;
mod util;

pub const PLUGIN_NAME: &str = "clnrod";

const OPT_DENY_MESSAGE: &str = "clnrod-denymessage";
const OPT_LEAK_REASON: &str = "clnrod-leakreason";
const OPT_BLOCK_MODE: &str = "clnrod-blockmode";
const OPT_CUSTOM_RULE: &str = "clnrod-customrule";
const OPT_PING_LENGTH: &str = "clnrod-pinglength";
const OPT_SMTP_USERNAME: &str = "clnrod-smtp-username";
const OPT_SMTP_PASSWORD: &str = "clnrod-smtp-password";
const OPT_SMTP_SERVER: &str = "clnrod-smtp-server";
const OPT_SMTP_PORT: &str = "clnrod-smtp-port";
const OPT_EMAIL_FROM: &str = "clnrod-email-from";
const OPT_EMAIL_TO: &str = "clnrod-email-to";
const OPT_NOTIFY_VERBOSITY: &str = "clnrod-notify-verbosity";

#[tokio::main]
#[allow(clippy::too_many_lines)]
async fn main() -> Result<(), anyhow::Error> {
    unsafe { std::env::set_var("CLN_PLUGIN_LOG", "clnrod=debug,info") };
    log_panics::init();

    let state = PluginState::new();
    let config_defaults = state.config.lock().clone();

    let opt_deny_message: DefaultStringConfigOption = ConfigOption::new_str_with_default(
        OPT_DENY_MESSAGE,
        &config_defaults.deny_message,
        "Message that clnrod sends to a peer when it rejects a channel.",
    )
    .dynamic();
    let opt_leak_reason: DefaultBooleanConfigOption = ConfigOption::new_bool_with_default(
        OPT_LEAK_REASON,
        config_defaults.leak_reason,
        "Include the rejection reason in the message to the peer.",
    )
    .dynamic();

    let default_block_mode = config_defaults.block_mode.to_string();
    let opt_block_mode: DefaultStringConfigOption = ConfigOption::new_str_with_default(
        OPT_BLOCK_MODE,
        &default_block_mode,
        "Set the block mode to 'allow' or 'deny'.",
    )
    .dynamic();

    let opt_custom_rule: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_CUSTOM_RULE,
        "Set the custom rule to accept channels. See README.md.",
    )
    .dynamic();

    let opt_ping_length: DefaultIntegerConfigOption = ConfigOption::new_i64_with_default(
        OPT_PING_LENGTH,
        i64::from(config_defaults.ping_length),
        "Set the ping message length in bytes (1 to 65531).",
    )
    .dynamic();

    let opt_smtp_username: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_SMTP_USERNAME,
        "Set the SMTP username for email notifications.",
    )
    .dynamic();
    let opt_smtp_password: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_SMTP_PASSWORD,
        "Set the SMTP password for email notifications.",
    )
    .dynamic();
    let opt_smtp_server: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_SMTP_SERVER,
        "Set the SMTP server for email notifications.",
    )
    .dynamic();
    let opt_smtp_port: IntegerConfigOption = ConfigOption::new_i64_no_default(
        OPT_SMTP_PORT,
        "Set the SMTP server port for email notifications.",
    )
    .dynamic();
    let opt_email_from: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_EMAIL_FROM,
        "Set the sender address for email notifications.",
    )
    .dynamic();
    let opt_email_to: StringConfigOption = ConfigOption::new_str_no_default(
        OPT_EMAIL_TO,
        "Set the recipient address for email notifications.",
    )
    .dynamic();

    let default_notify_verbosity = config_defaults.notify_verbosity.to_string();
    let opt_notify_verbosity: DefaultStringConfigOption = ConfigOption::new_str_with_default(
        OPT_NOTIFY_VERBOSITY,
        &default_notify_verbosity,
        "Set email notification verbosity. Use 'error', 'accepted', or 'all'.",
    )
    .dynamic();

    let confplugin = match Builder::new(tokio::io::stdin(), tokio::io::stdout())
        .rpcmethod(
            "clnrod-reload",
            "Reload allow, deny, and zeroconf list files.",
            clnrod_reload,
        )
        .rpcmethod_from_builder(
            RpcMethodBuilder::new("clnrod-testrule", clnrod_testrule)
                .description("Test a custom rule with simulated channel parameters.")
                .usage("pubkey public their_funding_sat rule"),
        )
        .rpcmethod(
            "clnrod-testmail",
            "Send a test email to check the email configuration.",
            clnrod_testmail,
        )
        .rpcmethod_from_builder(
            RpcMethodBuilder::new("clnrod-testping", clnrod_testping)
                .description("Measure ping times to a peer node in milliseconds.")
                .usage("pubkey [count] [length]"),
        )
        .rpcmethod_from_builder(
            RpcMethodBuilder::new("clnrod-managelists", clnrod_managelists)
                .description("Add or remove a public key in the allow, deny, or zeroconf list.")
                .usage("listtype operation pubkey"),
        )
        .setconfig_callback(setconfig_callback)
        .option(opt_deny_message)
        .option(opt_leak_reason)
        .option(opt_block_mode)
        .option(opt_custom_rule)
        .option(opt_ping_length)
        .option(opt_smtp_username)
        .option(opt_smtp_password)
        .option(opt_smtp_server)
        .option(opt_smtp_port)
        .option(opt_email_from)
        .option(opt_email_to)
        .option(opt_notify_verbosity)
        .hook_typed("openchannel", openchannel_hook)
        .hook_typed("openchannel2", openchannel2_hook)
        .dynamic()
        .configure()
        .await?
    {
        Some(plugin) => {
            match read_config(plugin.configuration().lightning_dir, &plugin, &state).await {
                Ok(()) => &(),
                Err(e) => return plugin.disable(format!("{e}").as_str()).await,
            };
            log::info!("read config done");
            plugin
        }
        None => return Err(anyhow!("Error configuring clnrod!")),
    };
    let proxy = match get_proxy(&confplugin) {
        Ok(p) => p,
        Err(e) => {
            return confplugin
                .disable(&format!("Error getting proxy: {e}"))
                .await;
        }
    };
    state.config.lock().proxy = proxy;
    match confplugin.start(state).await {
        Ok(plugin) => {
            let aliasclone = plugin.clone();
            tokio::spawn(async move {
                time::sleep(Duration::from_secs(60 * 10)).await;
                loop {
                    match tasks::refresh_alias_cache(aliasclone.clone()).await {
                        Ok(()) => (),
                        Err(e) => log::warn!("Error in refresh_alias_cache thread: {e}"),
                    }
                    time::sleep(Duration::from_secs(60 * 60)).await;
                }
            });
            let evictclone = plugin.clone();
            tokio::spawn(async move {
                time::sleep(Duration::from_secs(60 * 10)).await;
                loop {
                    tasks::evict_cache(&evictclone);
                    time::sleep(Duration::from_secs(60 * 10)).await;
                }
            });
            plugin.join().await
        }
        _ => Err(anyhow!("Error starting clnrod!")),
    }
}

#[derive(Parser)]
#[grammar = "rules.pest"]
pub struct RulesParser;
