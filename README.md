# Wattmarea Gateway

Reads the energy meters at home, on your own network, and sends the readings to [Wattmarea](https://github.com/OOTTEE/wattmarea). The devices' passwords never leave your home, and nothing from outside connects to it.

```mermaid
flowchart LR
    m1[Shelly EM] -- HTTP --> g[Gateway<br>at home]
    m2[Other meters] -- HTTP --> g
    g -- HTTPS --> w[Wattmarea]
```

## What it can read

| Device | `kind` | Access |
|---|---|---|
| First-generation Shelly: EM, 3EM, 1PM, Plug S... | `shelly_gen1` | HTTP, with user and password (Basic) or without them |

Later generations of Shelly can't be read yet; `discover` shows them too. Another technology is one more file: see [Adding a technology](#adding-a-technology).

## Install

You need Docker with Compose on a machine that is always on, and Wattmarea 0.7.0 or later. The [Wiki](https://github.com/OOTTEE/wattmarea-gateway/wiki) explains how to [install](https://github.com/OOTTEE/wattmarea-gateway/wiki/Install) it, its [settings](https://github.com/OOTTEE/wattmarea-gateway/wiki/Configuration) and what to do when [something fails](https://github.com/OOTTEE/wattmarea-gateway/wiki/Troubleshooting).

## How it works

- It reads every device at once, every 10 seconds. If one fails, the others go on; it is tried again after 10 seconds, then 20, up to 5 minutes.
- A device is known by its MAC, not by its address: if the router gives the address to another one, its readings aren't mixed.
- What can't be sent waits in memory, up to 20,000 readings, and is sent in order. Usage isn't lost even if the gateway stops, because it comes from the device's accumulated counter.
- The log says when something starts failing and when it recovers, not every attempt.

## Security

- The token can only send readings. If it is lost, revoke it in Wattmarea and create another.
- `gateway.toml` keeps the passwords unencrypted, because the gateway needs them. It doesn't start if any user of the machine can open the file, and errors never quote it.
- The token only travels unencrypted inside your home: for any other address, `server` must be `https`.
- First-generation Shelly devices only speak HTTP: their password travels unencrypted over your network.
- Redirects aren't followed, neither from the devices nor from the server, and it only connects to the addresses in `gateway.toml`.

## Development

`./check.sh` checks format, warnings and tests. The tests use no real device or server.

Instructions to install, configure and solve problems go in the Wiki, not here. If a change affects them, or the text of an error, update the Wiki when the version comes out.

### Adding a technology

1. Add its `kind` to `Kind`, in `src/config.rs`.
2. Implement `Device` in a new file in `src/device/`: it returns the power and the accumulated counter of each channel.
3. Add it to `open`, in `src/device/mod.rs`, and to the table above.

### Versions

Write the number in `Cargo.toml` and its changes in `CHANGELOG.md`. When a `vX.Y.Z` tag of `main` is pushed, GitHub publishes the image for x86 and ARM and the release.

## License

[MIT Non-Commercial](LICENSE): free for any non-commercial use.
