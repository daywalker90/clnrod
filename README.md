<table border="0">
  <tr>
    <td>
      <a href="https://github.com/daywalker90/clnrod/actions/workflows/latest_v26.06.yml">
        <img src="https://github.com/daywalker90/clnrod/actions/workflows/latest_v26.06.yml/badge.svg?branch=master">
      </a>
    </td>
    <td>
      <a href="https://github.com/daywalker90/clnrod/actions/workflows/master_v26.06.yml">
        <img src="https://github.com/daywalker90/clnrod/actions/workflows/master_v26.06.yml/badge.svg?branch=master">
      </a>
    </td>
  </tr>
  <tr>
    <td>
      <a href="https://github.com/daywalker90/clnrod/actions/workflows/latest_v26.12.yml">
        <img src="https://github.com/daywalker90/clnrod/actions/workflows/latest_v26.12.yml/badge.svg?branch=master">
      </a>
    </td>
    <td>
      <a href="https://github.com/daywalker90/clnrod/actions/workflows/master_v26.12.yml">
        <img src="https://github.com/daywalker90/clnrod/actions/workflows/master_v26.12.yml/badge.svg?branch=master">
      </a>
    </td>
  </tr>
</table>

# clnrod
`clnrod` is a Core Lightning (CLN) plugin that accepts or rejects incoming channel opens. It uses allow lists, deny lists, zeroconf lists, and custom rules.

* [Installation](#installation)
* [Building](#building)
* [Documentation](#documentation)
* [Options](#options)

# Installation
For general plugin installation instructions, read the CLN plugins repository [README.md](https://github.com/lightningd/plugins/blob/master/README.md#Installation).

Download release binaries from the [release](https://github.com/daywalker90/clnrod/releases) page. The release page includes binaries for these targets:
* `x86_64-linux-gnu`
* `armv7-linux-gnueabihf` (Raspberry Pi 32-bit)
* `aarch64-linux-gnu` (Raspberry Pi 64-bit)
* `universal-apple-darwin` (macOS x86_64 and aarch64)

If you do not know your architecture, run `uname -m`.

# Building
You can build `clnrod` from source instead of downloading a release binary.

1. Clone the repository:

```
git clone https://github.com/daywalker90/clnrod.git
```

2. Install a recent Rust toolchain. We recommend [rustup](https://rustup.rs/).

3. Run this command inside the `clnrod` folder:

```
cargo build --release
```

This command builds the binary at `target/release/clnrod`.

Note: The release workflow builds release binaries with the `optimized` profile.

# Documentation
Install `clnrod` as an `important-plugin` to make sure it checks every incoming channel open. With `important-plugin`, CLN stops if `clnrod` crashes. If you install `clnrod` as a normal plugin and it crashes, CLN accepts all channels without `clnrod` checks.

When a custom rule sends HTTP requests, `clnrod` uses the CLN proxy if you enable `always-use-proxy`.

## RPC methods
This plugin adds these RPC methods:

* **`clnrod-managelists`** *listtype* *operation* *pubkey*
    * Adds or removes a node public key in `allowlist.txt`, `denylist.txt`, or `zeroconflist.txt`.
    * Creates a lock file (`allowlist.txt.lock`, `denylist.txt.lock`, or `zeroconflist.txt.lock`) to prevent concurrent writes.
    * Removes stale lock files older than 60 seconds automatically. Returns an error if it waits more than 120 seconds for the lock.
    * *listtype*: Use `allow`, `deny`, or `zeroconf`.
    * The list type must match your block mode. Use `allow` only in `allow` mode and `deny` only in `deny` mode. You can always use `zeroconf`.
    * *operation*: Use `add` or `remove`.
    * *pubkey*: The node public key to add or remove.
* **`clnrod-reload`**
    * Reloads `allowlist.txt`, `denylist.txt`, and `zeroconflist.txt`.
    * Ignores empty lines and lines that start with `#` or `//` in all list files.
* **`clnrod-testrule`** *pubkey* *public* *their_funding_sat* *rule*
    * Tests a custom *rule* with a simulated channel open from *pubkey*.
    * Uses the *public* and *their_funding_sat* values you provide.
    * Sends a test email if you configure email notifications.
    * Example: `lightning-cli clnrod-testrule -k pubkey=02eadbd9e7557375161df8b646776a547c5cbc2e95b3071ec81553f8ec2cea3b8c public=true their_funding_sat=1000000 rule='amboss_terminal_web_rank < 1000'`
* **`clnrod-testmail`**
    * Sends a test email to check your email configuration.
* **`clnrod-testping`** *pubkey* [*count*] [*length*]
    * Measures the round-trip ping time to *pubkey* in milliseconds.
    * Sends *count* pings (default: `3`) with a message size of *length* bytes (default: `clnrod-pinglength`).
    * Returns the minimum, average, median, and maximum ping times in milliseconds.

## Blockmode: allow
In `allow` mode, `clnrod` evaluates each incoming channel open in this order:
1. If the peer public key is in `~/.lightning/<network>/clnrod/allowlist.txt`, `clnrod` accepts the channel. It skips the custom rule.
2. If the peer public key is not in `allowlist.txt`, `clnrod` checks the custom rule. If no custom rule exists, `clnrod` rejects the channel.
3. If the custom rule returns `true`, `clnrod` accepts the channel. If it returns `false`, `clnrod` rejects the channel.

## Blockmode: deny
In `deny` mode, `clnrod` evaluates each incoming channel open in this order:
1. If the peer public key is in `~/.lightning/<network>/clnrod/denylist.txt`, `clnrod` rejects the channel. It skips the custom rule.
2. If the peer public key is not in `denylist.txt`, `clnrod` checks the custom rule. If no custom rule exists, `clnrod` accepts the channel.
3. If the custom rule returns `true`, `clnrod` accepts the channel. If it returns `false`, `clnrod` rejects the channel.

## Zeroconf channels
When a peer requests a zeroconf channel (bit 50: `option_zeroconf`), its public key must be in `zeroconflist.txt`. All other rules from your block mode and custom rule still apply. Zeroconf (`mindepth=0`) applies only to v1 channel opens (`openchannel`). It does not apply to v2 dual-funded opens (`openchannel2`).

## Logs/E-mails
Email configuration is optional. `clnrod` always writes all events to the log.
* `clnrod` logs accepted channels immediately. It also sends an email immediately when `clnrod-notify-verbosity` allows it.
* `clnrod` limits rejection emails (list rejections, custom rule rejections, and errors) to at most one per peer every 24 hours. This limit prevents excessive emails from repeated retries.
* `clnrod` does not limit log output. It writes every rejection to the log.
* Set `clnrod-notify-verbosity` to control which event types trigger emails.

## Abuse protection
`clnrod` tracks rejected peers that have no node announcement or no channels in your gossip graph. After 3 rejected attempts within 2 hours, `clnrod` rejects that peer immediately for up to 2 hours without running data lookups. This rule also applies to custom rules that do not use `cln_` variables.

Abuse protection does not apply to peers in `allowlist.txt` or `zeroconflist.txt`. When `clnrod` accepts a channel from a tracked peer, it removes that peer from the list. The list holds at most 1000 entries, and `clnrod` removes each entry after 24 hours.

## Custom rule
You can use these operators and values in a custom rule:
* `&&`: logical AND
* `||`: logical OR
* `()`: parentheses to set the order of operations
* `==`: equal to
* `!=`: not equal to
* `>=`: greater than or equal to
* `<=`: less than or equal to
* `>`: greater than
* `<`: less than
* Boolean values: `true`, `false`, `1`, or `0`

### Variables
Variable prefixes show the data source:
* `cln_`: queries your local CLN gossip graph.
* `amboss_`: queries the [Amboss](https://amboss.space) API.
* `oneml_`: queries the [1ML](https://1ml.com/) API.

Exceptions: `cln_multi_channel_count` reads your local channel list. `their_funding_sat` and `public` come from the channel open request. `ping` measures a live ping to the peer.

`clnrod` caches collected data for 1 hour (up to 1000 entries). Changing `clnrod-customrule` clears this cache.

* `their_funding_sat`: The funding amount from the peer in sats.
* `public`: `true` if the peer opens a public channel, otherwise `false`.
* `ping` (:warning: DO NOT USE ON CLN 25.05 OR OLDER: the CLN `ping` command can hang and require a node restart.): The median round-trip time of 3 pings in milliseconds. Each ping sends `clnrod-pinglength` bytes (default: `256`). On a timeout or error, `clnrod` logs the problem and uses `5000` instead of rejecting the channel directly. Enable email notifications or monitor your logs for `Clnrod ping TIMEOUT`.
* `cln_node_capacity_sat`: The total capacity of the peer in sats.
* `cln_channel_count`: The number of channels the peer has.
* `cln_multi_channel_count`: The number of active or opening channels between you and the peer, including the current open request. Use this variable to limit multiple channels with the same peer.
* `cln_has_clearnet`: `true` if the peer publishes a clearnet address, otherwise `false`.
* `cln_has_tor`: `true` if the peer publishes a Tor address, otherwise `false`.
* `cln_anchor_support`: `true` if the peer supports anchor channels, otherwise `false`.
* `oneml_capacity`: The capacity rank from 1ML.
* `oneml_channelcount`: The channel count rank from 1ML.
* `oneml_age`: The age rank from 1ML.
* `oneml_growth`: The growth rank from 1ML.
* `oneml_availability`: The availability rank from 1ML.
* `amboss_capacity_rank`: The capacity rank from Amboss.
* `amboss_channels_rank`: The channels rank from Amboss.
* `amboss_has_email`: `true` if the peer publishes an email address on Amboss, otherwise `false`.
* `amboss_has_linkedin`: `true` if the peer publishes a LinkedIn contact on Amboss, otherwise `false`.
* `amboss_has_nostr`: `true` if the peer publishes a Nostr public key on Amboss, otherwise `false`.
* `amboss_has_telegram`: `true` if the peer publishes a Telegram handle on Amboss, otherwise `false`.
* `amboss_has_twitter`: `true` if the peer publishes a Twitter handle on Amboss, otherwise `false`.
* `amboss_has_website`: `true` if the peer publishes a website address on Amboss, otherwise `false`.
* `amboss_terminal_web_rank`: The [terminal.lightning](https://terminal.lightning.engineering/) rank from the Amboss API.

Example:
`their_funding_sat >= 1000000 && their_funding_sat <= 50000000 && cln_multi_channel_count<=1 && (amboss_has_email==true || amboss_has_nostr==true)`

This rule accepts a channel when all of these conditions are true:
* The peer funds between `1000000` and `50000000` sats.
* You do not already have an active or opening channel with this peer.
* The peer publishes an email address or a Nostr public key on Amboss.

# How to set options
`clnrod` is a dynamic plugin with dynamic options. You can start `clnrod` while CLN runs and change its options without restarting CLN.

You can set options in two ways:

1. Pass options when you start the plugin dynamically.
   * Example: `lightning-cli -k plugin subcommand=start plugin=/path/to/clnrod clnrod-blockmode=allow`

2. Save options permanently in the CLN configuration file.
   * Example: `lightning-cli setconfig clnrod-blockmode allow`
   * :warning: While CLN runs, use [setconfig](https://docs.corelightning.org/reference/lightning-setconfig) instead of editing the configuration file manually. Manual edits that shift line numbers can cause CLN to crash when you run `setconfig`.
   * :warning: If your configuration file contains `clnrod` options, make sure CLN loads `clnrod` at startup. Add `plugin=/path/to/clnrod` to the configuration file, or put a symlink to `clnrod` in your `plugins` folder. CLN refuses to start if the configuration file contains options for an unloaded plugin.

You can combine both methods. If you set the same option with both methods, CLN uses the most recent value.

# Options
### General
* `clnrod-denymessage`: Message that `clnrod` sends to a rejected peer. This value cannot be empty. Default: `CLNROD: Channel rejected by channel acceptor, sorry!`.
* `clnrod-leakreason`: Include the rejection reason in the message to the peer. Default: `false`.
* `clnrod-blockmode`: Set the block mode to `allow` or `deny`. Default: `deny`. With no configuration, `clnrod` accepts all channels. See [Documentation](#documentation).
* `clnrod-customrule`: Custom rule that `clnrod` uses to accept channels. See [Custom rule](#custom-rule). Default: none. Set to `""` with `setconfig` to clear the rule.
* `clnrod-pinglength`: Ping message length in bytes for custom rules (`1` to `65531`). Default: `256`.

### Email
Email delivery requires STARTTLS (for example, port 587). `clnrod` does not support implicit TLS (for example, port 465).
* `clnrod-smtp-username`: SMTP username for email notifications.
* `clnrod-smtp-password`: SMTP password for email notifications.
* `clnrod-smtp-server`: SMTP server address for email notifications.
* `clnrod-smtp-port`: SMTP server port for email notifications.
* `clnrod-email-from`: Sender email address for email notifications.
* `clnrod-email-to`: Recipient email address for email notifications.
* `clnrod-notify-verbosity`: Set email notification verbosity (case-insensitive). Default: `all`. Use one of these values:
    * `error`: errors during channel negotiation only.
    * `accepted`: errors and accepted channels.
    * `all`: errors, accepted channels, and rejected channels.
