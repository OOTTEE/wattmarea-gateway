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

You need Docker or Podman on a machine that is always on, and Wattmarea 0.6.0 or later.

1. Download [`compose.yaml`](compose.yaml) and [`gateway.example.toml`](gateway.example.toml) into a folder.
2. Create your settings, closed to other users:

   ```sh
   cp gateway.example.toml gateway.toml
   chmod 600 gateway.toml
   ```

3. Find your devices, with your own network:

   ```sh
   docker compose run --rm gateway discover 192.168.1.0/24
   ```

4. Create a gateway in Wattmarea and copy its token. Until there is a screen for it, with the [API](https://github.com/OOTTEE/wattmarea/blob/main/docs/how-it-works.md#readings-from-a-gateway): `POST /api/gateways`.
5. Write in `gateway.toml` the address of Wattmarea, the token, and each device with its user and password.
6. Check that every device answers, and start:

   ```sh
   docker compose run --rm gateway check
   docker compose up -d
   ```

The container runs as the user who owns `gateway.toml`. If yours isn't 1000, put `OWNER=$(id -u):$(id -g)` in an `.env` file. With rootless Podman, use `OWNER=0:0`: inside the container, that is you.

In Wattmarea, choose which of the devices it sends are meters. One that was read through the Shelly cloud can change to the gateway and keeps its history.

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

### Adding a technology

1. Add its `kind` to `Kind`, in `src/config.rs`.
2. Implement `Device` in a new file in `src/device/`: it returns the power and the accumulated counter of each channel.
3. Add it to `open`, in `src/device/mod.rs`, and to the table above.

### Versions

Write the number in `Cargo.toml` and its changes in `CHANGELOG.md`. When a `vX.Y.Z` tag of `main` is pushed, GitHub publishes the image for x86 and ARM and the release.

## License

[MIT Non-Commercial](LICENSE): free for any non-commercial use.
