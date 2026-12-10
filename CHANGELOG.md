# Changelog

## [0.7.2] - 2026-12-10

### Changed
- `clnrod` now requires Rust 1.95.0 (MSRV) and uses updated dependencies, including `cln-rpc` 0.8 and `cln-plugin` 0.8.
- `clnrod-testmail` now waits for SMTP delivery. It returns delivery errors as RPC errors instead of reporting success immediately.
- `clnrod-testrule` now checks rule syntax before it collects peer data. Invalid rules fail immediately without lookups or pings.
- `clnrod-pinglength` and `clnrod-testping` now cap ping length at 65531 bytes (the BOLT 1 maximum). Values of 65532 or more tell the peer not to send a pong.
- Ping checks no longer sleep 250ms after the final ping.
- `clnrod` now applies the 24-hour cooldown per peer to ping timeout emails.

### Fixed
- `clnrod-testrule` no longer writes partial peer data to `peerdata_cache`. Missing fields now return an error instead of panicking during later channel opens.
- You can now clear `clnrod-customrule` with `setconfig` by setting it to `""`.
- Clearing required SMTP options with `setconfig` now disables email sending. Setting `clnrod-smtp-port` to `0` also disables it.
- Rules that use `cln_multi_channel_count` without gossip `cln_*` variables no longer require gossip data. They no longer fail with `COLLECT_DATA ERROR` for unannounced peers.
- `clnrod` now treats nodes unknown to Amboss or 1ML as missing data and uses worst-case defaults. Null or partial Amboss replies and 1ML HTTP 404 or null ranks no longer retry and fail with `COLLECT_DATA ERROR`.
- Switching `clnrod-blockmode` with `setconfig` now swaps the block mode and reloaded pubkey list atomically. Incoming channel opens no longer check the wrong list.
- `clnrod` now swaps `alias_cache` atomically after it fetches `listnodes`. Notifications no longer show `alias: N/A` during a refresh or after a failed refresh.
- `clnrod-managelists` now adds a leading newline before appending to files without a trailing newline. It writes lowercase pubkeys and matches pubkeys case-insensitively on removal.
- `clnrod` now serializes `clnrod-managelists`, `clnrod-reload`, and block mode changes to prevent duplicates and race conditions.
- `clnrod` now trims leading and trailing whitespace in pubkey and zeroconf list files. Whitespace-only lines no longer fail parsing.
- Custom rules now accept leading whitespace and CRLF (`\r`) line endings.
- `clnrod` no longer logs or emails rejected zeroconf channel requests as accepted. Peers not in `zeroconflist.txt` no longer clear abuse tracking before rejection.
- Notifications now use peer data from the current attempt instead of `peerdata_cache`. Allowlist, denylist, and error emails no longer show stale data from earlier attempts or `clnrod-testrule`.
- Caches, abuse tracking, and API rate limiters now use monotonic `Instant` clocks instead of wall-clock time. This prevents unsigned timestamp underflows and protects TTLs and cooldowns from clock jumps.
- Cache hits in `peerdata_cache` no longer reset the 1-hour TTL.
- `clnrod` now records abuse entries only after a custom rule rejection or error, not for accepted channels.
- Abuse cache eviction now uses `max(last_try, last_notified)` so `clnrod` keeps recently notified entries longer.
- Feature-bit checks no longer discard an earlier match when a later bit exceeds the peer's feature bitfield.
- Updated stale RPC names, option and RPC help text, usage examples, and typos in logs and `README.md`.

## [0.7.1] - 2026-10-22

### Changed
- updated dependencies in response to 6 RUSTSEC security advisories: RUSTSEC-2026-0346, RUSTSEC-2026-0349, RUSTSEC-2026-0347, RUSTSEC-2026-0348, RUSTSEC-2026-0382, and RUSTSEC-2026-0381

## [0.7.0] - 2026-09-28

### Added
- clnrod now automatically uses your CLN proxy if it is configured with `always-use-proxy`

### Changed
- updated bitreq dependency to 0.4

## [0.6.2] - 2026-09-13

### Changed
- repeated channel rejections are now cached for unannounced nodes for 2h
- repeated channel rejections are now only sending one email per node id per 24h

## [0.6.1] - 2026-08-29

### Changed
- the ``ping`` custom rule variable now uses the median of all ping measurements instead of the average
- ``clnrod-testping`` now returns an accurate median (mean of the two middle values if an even number of pings was measured)
- email notifications are no longer awaited during the channel open hook, so channel opening is no longer delayed by a slow SMTP server
- ``clnrod-managelists`` lock files are now automatically removed if they are stale (older than 60 seconds) and acquisition fails with an error after 120 seconds instead of hanging forever
- 1ML and Amboss data fetches now have an explicit timeout
- custom rules with integer literals greater than ``u64::MAX`` are rejected at ``setconfig`` time
- updated dependencies

### Fixed
- switching the block mode with ``setconfig`` now reloads the correct list file (``allowlist.txt``/``denylist.txt``); if the reload fails the previous block mode is restored
- ``clnrod-testrule`` no longer uses cached data and always fetches fresh data for the tested peer
- ``clnrod-testrule`` no longer overflows when given a very large ``their_funding_sat``
- empty or comment lines (``#`` and ``//``) in the list files are now ignored
- improved email address parsing for ``clnrod-email-from``/``clnrod-email-to``
- cache entries are now evicted once they are older than one hour (checked every 10 minutes), and the peer data cache is capped at 1000 entries (oldest entry is evicted), so it can no longer grow without bound
- fixed a typo in the ``clnrod-testrule`` error message

## [0.6.0] - 2026-06-07

### Added
- new file to allow for zeroconf channels: `zeroconflist.txt`. If a channel tries to open a zeroconf channel (bit 50: `option_zeroconf`) it must be in the `zeroconflist.txt` file to be allowed to do so. All other restrictions from your block mode still apply!
- `clnrod-managelists`: manage all list files with this new rpc, see README.md for documentation

### Changed
- `clnrod-reload` will also reload `zeroconflist.txt`
- `clnrod-testrule` now also works with positional arguments
- updated `cln-rpc` and `cln-plugin` to v0.7
- replaced `reqwest` with smaller `bitreq` dependency

### Fixed
- amboss API parsing fix for missing `extensions` field

## [0.5.1] - 2026-03-29

### Changed
- updated `cln-rpc` and `cln-plugin` dependencies

## [0.5.0] - 2025-10-21

### Added
- new custom rule variable ``cln_multi_channel_count`` to restrict the number of multiple channels per peer
- new boolean option to leak the reason in the reject message: ``clnrod-leakreason``, defaults to `false`
- method usage returned by ``lightning-cli help``
- defaults for options returned by ``lightning-cli listconfigs``
- ``clnrod-testping`` also returns the median ping

### Changed
- empty ``clnrod-denymessage`` no longer allowed, please let your peer know it's not a lightning bug
- ``clnrod-testping`` now connects automatically to the peer
- ``clnrod-testping`` length argument now defaults to ``clnrod-pinglength``
- all ping measurements were subtracted by a rpc delay amount but after pings started working properly in 25.09 it turns out this would lead to unrealistically low pings, so i removed that and as a result pings might be slightly higher now

### Fixed
- cache invalidation bug: multiple quick (within 1 hour) opening attempts from the same peer with different opening specific data (e.g. different ``their_funding_sat``) would use the oldest value from cache

## [0.4.3] - 2025-10-16

### Added
- added node alias to all notifications if available

## [0.4.2] - 2025-03-11

### Changed

- upgrade dependencies

## [0.4.1] - 2024-12-10

### Changed

- upgrade dependencies

## [0.4.0] - 2024-10-20

### Added
- new custom rule variable ``ping``: check the time it takes to send a ``clnrod-pinglength`` bytes long message to the opening peer and back. Defaults to the average of 3 pings with 256 bytes length. Timeouts and errors will log but not flat out reject the channel, instead the timeout value of 5000 will be used. It is recommended to have email notifications on or watch the logs for ping timeouts (``Clnrod ping TIMEOUT``), since i encountered a rare case of CLN's ping getting stuck, requiring a node restart
- new rpc method ``clnrod-testping`` *pubkey* [*count*] [*length*]: try the ping measurements with a few options
- new option ``clnrod-pinglength``: set the length of the ping message for the custom rule check. Defaults to 256 bytes
- more precise feedback if a custom rule rejects a peer, lists offending comparisons (non-exhaustive) that caused the rejection and their actual value

## [0.3.0] - 2024-09-23

### Added

- nix flake (thanks to @RCasatta)

### Changed
- updated dependencies to fix dependabot alert for ``quinn-proto``

## [0.2.1] - 2024-06-06

### Changed

- `clnrod-denymessage` defaults to `CLNROD: Channel rejected by channel acceptor, sorry!` now, because an opener could mistake an empty message for lightning being broken.

## [0.2.0] - 2024-06-05

### Added

- Collected data appended to email body
- `clnrod-testrule`: also sending an email if configured

### Fixed

- `clnrod-testrule`: clear cache for tested pubkey first, so we fetch new data for a different custom rule
- `cln_node_capacity_sat`: was in msat precision internally
- Correctly deserialize `Amboss` API's empty strings for `amboss_has_telegram` as not having a telegram handle

### Changed

- Options code refactored. All options are now natively dynamic. Read the updated README section on how to set options for more information
- Because of the above ``cln-reload`` now only reloads the content of your ``allowlist.txt``/``denylist.txt``, everything else is handled by the new options code
- If an API returns successfully but has no data we assume the worst values instead of throwing an error

## [0.1.0] - 2024-05-02

### Added

- initial release
