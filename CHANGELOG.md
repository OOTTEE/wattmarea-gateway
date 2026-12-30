# Changelog

Format based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [semantic versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-30

### Added

- Reads first-generation Shelly devices on the home network, each with its own user and password, and sends the readings to Wattmarea 0.6.0 or later.
- `check` reads each device once, and `discover` looks for Shelly devices.
- Keeps in memory what can't be sent and sends it later.
