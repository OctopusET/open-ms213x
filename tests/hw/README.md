# MS213x Hardware Test Suite

Linux hardware validation suite for MacroSilicon MS2130, MS2131, MS2130S, and
MS2131S capture devices. Runs against stock and `libre213x` firmware with a
read-only guard on stock devices.

## Dependencies

- Required: Python 3.10+, `ms213xtool`, `v4l2-compliance`, `edid-decode`
  (`v4l-utils`), `aplay`, `arecord` (`alsa-utils`).
- Optional: `numpy` and `Pillow` for faster Tier 1 image checks and MJPEG
  decoding (stdlib fallback built in, `ffmpeg` used for MJPEG without `Pillow`).
- Optional HDMI backends: `swaymsg`/`swaybg`, `xrandr`/`feh`, `modetest`, or
  `--display-backend manual`.

## Usage

Run from `tests/hw` or set `PYTHONPATH=tests/hw`:

```sh
# Offline unit tests
python3 -m ms213x_hwtest self-test

# Tier 0 check (no HDMI input)
python3 -m ms213x_hwtest run --port 8-1.1 --tier 0 -o out/stick01_t0.json

# Stock vs libre213x HDMI loopback comparison
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --hdmi-alsa hw:0,9 --profile quick -o out/stock.json
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --hdmi-alsa hw:0,9 --profile quick -o out/open.json
python3 -m ms213x_hwtest compare out/stock.json out/open.json -o out/scorecard.html

# 1-hour soak
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --profile soak-1h -o out/soak_1h.json
```

Opt-in Tier 0 flags:

- `--audit-flash`: read-only SPI flash SHA-256 readback.
- `--test-cold-reset`: 5 Mask ROM cold-reset dry-run cycles (no flash writes, requires `CAP2_COLD_RESET`).

## Zipapp

```sh
python3 -m zipapp tests/hw \
  -m "ms213x_hwtest.__main__:main" \
  -p "/usr/bin/env python3" \
  -o ms213x-hwtest.pyz

./ms213x-hwtest.pyz self-test
./ms213x-hwtest.pyz run --port 8-1.1 --tier 0 -o stick01_t0.json
```
