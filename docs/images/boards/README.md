# Board Photo Guidelines

Guidelines for photographing MS2130, MS2131, MS2130S, and MS2131S capture card PCBs submitted alongside [docs/tested-boards.md](../../tested-boards.md) reports.
Clear, straight-on photos let maintainers verify silicon revisions, SPI NOR flash capacity, SDRAM, audio codecs, and PCB strap differences without needing physical hardware in hand.

## Photo Checklist

Capture all applicable views before reassembling the enclosure:

1. **Exterior ports (`ext`)**: Show every HDMI IN, HDMI OUT, USB, and 3.5 mm jack in one or two clear views.
2. **Full PCB top (`top`)**: Straight-on view of the component side with silkscreen labels readable.
3. **Full PCB bottom (`bottom`)**: Straight-on view of the underside showing any back-side ICs, test pads, or straps.
4. **Main SoC close-up (`soc`)**: Macro view of the QFN-64 or LQFP-100 MacroSilicon IC so all laser-etched marking lines and pin 1 dot are sharp.
5. **SPI NOR flash close-up (`flash`)**: Macro view of the SOIC-8 SPI flash IC markings (pin 1 dot and full part code) and nearby traces.
6. **Audio / auxiliary ICs (`codec`, optional)**: Macro view of the external audio codec (`CJC8988`), line-in ADC (`ES7240`), or SDRAM IC if markings are not already legible in `top` or `bottom`.

## Filename Convention

Name each image using lowercase ASCII kebab-case:

```text
<chip>-<board-slug>-<view>.jpg
```

- `<chip>`: `ms2130`, `ms2131`, `ms2130s`, `ms2131s`, or `unknown` if unconfirmed.
- `<board-slug>`: Short descriptive identifier (vendor, model, or form factor), such as `generic-loopout` or `stick-usbc`.
- `<view>`: `ext`, `top`, `bottom`, `soc`, `flash`, or `codec`.

Examples:

- `ms2131s-generic-loopout-ext.jpg`
- `ms2131s-generic-loopout-top.jpg`
- `ms2131s-generic-loopout-bottom.jpg`
- `ms2131s-generic-loopout-soc.jpg`
- `ms2131s-generic-loopout-flash.jpg`
- `ms2131s-generic-loopout-codec.jpg`

Use `.jpg` (reasonable compression, target under 1 MiB per photo) or `.png` only when needed for small crops.

## Framing, Lighting, and Angle Guide

- **Shoot straight-on for full PCB views**: Hold the camera perpendicular (90 degrees) to the board for `top` and `bottom` so connector pinouts, `24 MHz` crystal routing, and silkscreen text (`U1`, `U2`, `J1`, `P2`) stay undistorted.
- **Use diffuse, angled lighting for IC markings**: MacroSilicon packages and dark SOIC-8 flash chips have faint laser markings that disappear under direct flash glare. Place a desk lamp at a shallow raking angle (around 30 to 45 degrees from the side) or bounce light off white paper.
- **Clean the IC top gently first**: If thermal pads, flux, or dust obscure the marking, wipe the package face lightly with a lint-free swab and let it dry completely before photographing.
- **Fill the frame on close-ups**: Use macro mode or move to the minimum focus distance so the IC fills most of the image, rather than shooting from far away and cropping a blurry thumbnail.
- **Check readability at 100% zoom**: Verify that every character of the SoC part line, date/lot code, and SPI flash part number can be read unambiguously before closing the case.
- **Strip EXIF metadata**: Remove camera GPS and device metadata from images before uploading or attaching them to a board report.
