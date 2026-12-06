use std::time::Duration;

use anyhow::{Error, anyhow};
use cln_plugin::Plugin;
use cln_rpc::primitives::PublicKey;
use lettre::{
    AsyncSmtpTransport,
    AsyncTransport,
    Message,
    Tokio1Executor,
    message::header::ContentType,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};

use crate::structs::{Config, NotifyVerbosity, PeerData, PluginState};

async fn send_mail(config: &Config, subject: &str, body: &str, html: bool) -> Result<(), Error> {
    let header = if html {
        ContentType::TEXT_HTML
    } else {
        ContentType::TEXT_PLAIN
    };

    let email = Message::builder()
        .from(config.email_from.clone().unwrap())
        .to(config.email_to.clone().unwrap())
        .subject(subject)
        .header(header)
        .body(body.to_owned())
        .unwrap();

    let creds = Credentials::new(config.smtp_username.clone(), config.smtp_password.clone());

    let tls_parameters = TlsParameters::builder(config.smtp_server.clone())
        .dangerous_accept_invalid_certs(false)
        .build_rustls()?;

    let mailer = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.smtp_server)?
        .credentials(creds)
        .tls(Tls::Required(tls_parameters))
        .port(config.smtp_port)
        .timeout(Some(Duration::from_secs(60)))
        .build();

    // Send the email
    let result = mailer.send(email).await;
    if result.is_ok() {
        log::info!(
            "Sent email with subject: `{}` to: `{}`",
            subject,
            config.email_to.as_ref().unwrap()
        );
        Ok(())
    } else {
        Err(anyhow!("Failed to send email: {result:?}"))
    }
}

fn resolve_alias(plugin: &Plugin<PluginState>, pubkey: Option<PublicKey>) -> String {
    if let Some(pk) = &pubkey {
        plugin
            .state()
            .alias_cache
            .lock()
            .get(pk)
            .cloned()
            .unwrap_or("N/A".to_owned())
    } else {
        "N/A".to_owned()
    }
}

fn log_notification(
    subject: &str,
    body: &str,
    pubkey: Option<PublicKey>,
    alias: &str,
    verbosity: &NotifyVerbosity,
) {
    let pubkey_str = pubkey.map_or("None".to_string(), |pk| pk.to_string());
    if *verbosity == NotifyVerbosity::Error {
        log::warn!("{subject}: pubkey: {pubkey_str} alias: {alias} message: {body}");
    } else {
        log::info!("{subject}: pubkey: {pubkey_str} alias: {alias} message: {body}");
    }
}

fn format_mail_body(
    alias: &str,
    pubkey: Option<PublicKey>,
    body: &str,
    collected_data: &str,
) -> String {
    format!(
        "alias:\n{}\n\npubkey:\n{}\n\nMessage:\n{}\n\nCollected data:\n{}",
        alias,
        pubkey.map_or("None".to_string(), |pk| pk.to_string()),
        body,
        collected_data
    )
}

pub async fn notify(
    plugin: &Plugin<PluginState>,
    subject: &str,
    body: &str,
    pubkey: Option<PublicKey>,
    peer_data: Option<&PeerData>,
    verbosity: NotifyVerbosity,
    allow_mail: bool,
) {
    let alias = resolve_alias(plugin, pubkey);
    let config = plugin.state().config.lock().clone();
    log_notification(subject, body, pubkey, &alias, &verbosity);

    if allow_mail && config.send_mail && config.notify_verbosity >= verbosity {
        let subject_clone = subject.to_owned();
        let collected_data = peer_data.map_or_else(|| "None".to_string(), ToString::to_string);
        let mail_body = format_mail_body(&alias, pubkey, body, &collected_data);
        tokio::spawn(async move {
            if let Err(e) = send_mail(&config, &subject_clone, &mail_body, false).await {
                log::warn!("Error sending mail: {e} pubkey: {pubkey:?}");
            }
        });
    }
}

pub async fn notify_sync(
    plugin: &Plugin<PluginState>,
    subject: &str,
    body: &str,
    pubkey: Option<PublicKey>,
    peer_data: Option<&PeerData>,
    verbosity: NotifyVerbosity,
) -> Result<(), Error> {
    let alias = resolve_alias(plugin, pubkey);
    let config = plugin.state().config.lock().clone();
    log_notification(subject, body, pubkey, &alias, &verbosity);

    let collected_data = peer_data.map_or_else(|| "None".to_string(), ToString::to_string);
    let mail_body = format_mail_body(&alias, pubkey, body, &collected_data);
    if let Err(e) = send_mail(&config, subject, &mail_body, false).await {
        log::warn!("Error sending mail: {e} pubkey: {pubkey:?}");
        return Err(e);
    }
    Ok(())
}
