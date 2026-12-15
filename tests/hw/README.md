# MS213x Hardware Test Suite

Firmware-agnostic Linux hardware validation suite for MacroSilicon MS2130,
MS2131, MS2130S, and MS2131S capture devices. Runs against stock and
`libre213x` firmware with a read-only guard on stock devices.

## Dependencies

- Required: Python 3.10+ (stdlib only for Tiers 0, 2, 3, and 4), `ms213xtool`,
  `v4l2-compliance` and `edid-decode` (`v4l-utils`), `aplay` and `arecord`
  (`alsa-utils`).
- Optional: `numpy` and `Pillow` (`PIL`) for faster Tier 1 image math and
  MJPEG decoding. A pure-Python stdlib fallback is built in, and `ffmpeg` is
  used for MJPEG if `Pillow` is absent.
- Optional HDMI loopback backends: `swaymsg`/`swaybg`, `xrandr`/`feh`,
  headless `modetest`, or `--display-backend manual` for an external HDMI
  pattern generator.

## Usage

Run from `tests/hw` (or set `PYTHONPATH=tests/hw`):

```sh
# Offline unit tests (no hardware required)
python3 -m ms213x_hwtest self-test

# Tier 0 zero-HDMI staging check (~15-30 s per stick)
python3 -m ms213x_hwtest run --port 8-1.1 --tier 0 -o out/stick01_t0.json

# Full A/B Stock vs Open loopback acceptance
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --hdmi-alsa hw:0,9 --profile quick -o out/stock.json
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --hdmi-alsa hw:0,9 --profile quick -o out/open.json

# Generate single-file offline HTML A/B scorecard (zero CDN)
python3 -m ms213x_hwtest compare out/stock.json out/open.json -o out/scorecard.html

# Long-run soak (writes atomic status.json and events.jsonl)
python3 -m ms213x_hwtest run --port 8-1.1 --hdmi-out DP-3 --profile soak-1h -o out/soak_1h.json
```

Opt-in Tier 0 flags:

- `--audit-flash`: include full read-only SPI image SHA-256 readback.
- `--test-cold-reset`: run 5 Mask ROM cold-reset cycles (`0xFC` dry-run with
  zero flash writes, refused on stock firmware or chips without
  `CAP2_COLD_RESET`).

## Zipapp Build

Package as a standalone `.pyz` archive:

```sh
python3 -m zipapp tests/hw \
  -m "ms213x_hwtest.__main__:main" \
  -p "/usr/bin/env python3" \
  -o ms213x-hwtest.pyz

./ms213x-hwtest.pyz self-test
./ms213x-hwtest.pyz run --port 8-1.1 --tier 0 -o stick01_t0.json
```
