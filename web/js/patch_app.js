// SPDX-License-Identifier: GPL-2.0-only
// Offline firmware inspector and patcher controller for open-ms213x.

import {
  CFG_KEYS,
  toHex,
  validateReplacementEdid,
} from './proto.js';
import {
  ContainerKind,
  OSD_LOGO_RAW_LEN,
  OSD_SLOT0_PADDED_END,
  encodeOsd4bppFromRgba,
  parseImage,
  patchFirmwareImage,
} from './image.js';

const $ = (id) => document.getElementById(id);

const state = {
  bytes: null,
  filename: null,
  report: null,
  edidBytes: null,
  osdFile: null,
  lastDownloadUrl: null,
};

function logLine(msg) {
  const el = $('log');
  if (!el) return;
  const ts = new Date().toISOString().slice(11, 23);
  el.textContent += `[${ts}] ${msg}\n`;
  el.scrollTop = el.scrollHeight;
}

function triggerDownload(bytes, filename) {
  if (state.lastDownloadUrl) {
    URL.revokeObjectURL(state.lastDownloadUrl);
  }
  const blob = new Blob([bytes], { type: 'application/octet-stream' });
  const url = URL.createObjectURL(blob);
  state.lastDownloadUrl = url;
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

function parseOptionalHex16(str) {
  const trimmed = String(str || '').trim();
  if (!trimmed || trimmed.toLowerCase() === 'default' || trimmed.toLowerCase() === '0xffff') {
    return 0xFFFF;
  }
  const hex = trimmed.replace(/^0x/i, '');
  if (!/^[0-9a-fA-F]{1,4}$/.test(hex)) {
    throw new Error(`Invalid 16-bit hex value: "${str}"`);
  }
  return parseInt(hex, 16);
}

function formatSummaryText(rep) {
  const lines = [
    `Container: ${rep.containerKind}, ${rep.fileSize} B (code=${rep.codeLen} B)`,
    `Checksums: hsum=0x${toHex(rep.storedHeaderSum, 4)} (${rep.headerChecksumOk ? 'OK' : 'FAIL'}), csum=0x${toHex(rep.storedCodeSum, 4)} (${rep.codeChecksumOk ? 'OK' : 'FAIL'})`,
    `SHA-256: ${rep.fullSha256}`,
  ];
  const vid = rep.header.vid === null ? 'default' : `0x${toHex(rep.header.vid, 4)}`;
  const pid = rep.header.pid === null ? 'default' : `0x${toHex(rep.header.pid, 4)}`;
  lines.push(
    `USB Header: VID=${vid}, PID=${pid}, video=${rep.header.videoSlot.value ?? '(default)'}, audio=${rep.header.audioSlot.value ?? '(default)'}`
  );
  if (rep.mscf) {
    lines.push(
      `MSCF: target=${rep.mscf.targetName}, fw=${rep.mscf.fwVerString}, caps=[${rep.mscf.caps.labels.join(', ') || 'none'}], crc=0x${toHex(rep.mscf.storedCrc16, 4)} (${rep.mscf.crcOk ? 'OK' : 'FAIL'})`
    );
  } else {
    lines.push('MSCF: none (stock or non-MSCF image; offline patching requires open-ms213x MSCF)');
  }
  if (rep.edids && rep.edids.length > 0) {
    const e = rep.edids[0].summary;
    const dtd = e.preferredTiming
      ? ` ${e.preferredTiming.hActive}x${e.preferredTiming.vActive}@${e.preferredTiming.refreshHz.toFixed(1)}Hz`
      : '';
    lines.push(
      `Embedded EDID: ${e.manufacturer} 0x${toHex(e.productCode, 4)} "${e.monitorName || ''}"${dtd} (${e.sizeBytes} B)`
    );
  }
  if (rep.osdSlots && rep.osdSlots.length > 0) {
    const s = rep.osdSlots[0];
    lines.push(`OSD Slot 0: ${s.width}x${s.height} 4bpp @ 0x${toHex(s.offset, 5)} (${s.coveragePct.toFixed(1)}% non-blank)`);
  }
  return lines;
}

function renderInspectSummary(rep) {
  const container = $('inspect-summary');
  container.textContent = '';
  for (const line of formatSummaryText(rep)) {
    const p = document.createElement('p');
    p.textContent = line;
    container.appendChild(p);
  }
}

function populatePatchForm(rep) {
  $('p-vid').value = rep.header.vid === null ? '' : `0x${toHex(rep.header.vid, 4)}`;
  $('p-pid').value = rep.header.pid === null ? '' : `0x${toHex(rep.header.pid, 4)}`;
  $('p-video-name').value = rep.header.videoSlot.value ?? '';
  $('p-audio-name').value = rep.header.audioSlot.value ?? '';

  if (rep.mscf) {
    const body = rep.mscf.body;
    $('p-serial').value = body.serial_override ?? 'auto';
    for (const key of CFG_KEYS) {
      const el = $(`p-${key.name}`);
      if (el) el.value = String(body[key.name]);
    }
    $('p-spdif_out_mode').disabled = !rep.mscf.caps.spdifOut;
    $('p-aspect_mode').disabled = !rep.mscf.caps.aspectMode;
    $('p-rgb_limit').disabled = rep.mscf.caps.sSeries;
  }
}

function updateUI() {
  const rep = state.report;
  const canPatch = Boolean(
    rep &&
    rep.headerChecksumOk &&
    rep.codeChecksumOk &&
    rep.mscf &&
    rep.mscf.crcOk
  );
  const canOsd = Boolean(
    canPatch &&
    rep.containerKind === ContainerKind.V3B_BANKED_OSD &&
    state.bytes &&
    state.bytes.length >= OSD_SLOT0_PADDED_END
  );

  $('sec-inspect').hidden = !rep;
  $('sec-header').hidden = !canPatch;
  $('sec-mscf').hidden = !canPatch;
  $('sec-edid-patch').hidden = !canPatch;
  $('sec-osd-patch').hidden = !canOsd;
  $('btn-patch').disabled = !canPatch;
  $('btn-edid-clear').disabled = !state.edidBytes;
  $('btn-osd-clear').disabled = !state.osdFile;
}

async function decodeOsdFile(file, { fit, dither }) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const isPng = bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4E && bytes[3] === 0x47;
  if (!isPng && file.name.toLowerCase().endsWith('.bin')) {
    if (bytes.length !== OSD_LOGO_RAW_LEN) {
      throw new Error(`Raw OSD bitmap must be exactly ${OSD_LOGO_RAW_LEN} bytes (got ${bytes.length})`);
    }
    return bytes;
  }
  const bmp = await createImageBitmap(file);
  try {
    const canvas = document.createElement('canvas');
    canvas.width = bmp.width;
    canvas.height = bmp.height;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(bmp, 0, 0);
    const imgData = ctx.getImageData(0, 0, bmp.width, bmp.height);
    return encodeOsd4bppFromRgba(bmp.width, bmp.height, imgData.data, { fit, dither });
  } finally {
    if (typeof bmp.close === 'function') bmp.close();
  }
}

async function handleBinLoad(file) {
  if (!file) return;
  state.bytes = new Uint8Array(await file.arrayBuffer());
  state.filename = file.name;
  state.report = null;
  state.edidBytes = null;
  state.osdFile = null;
  $('p-edid-file').value = '';
  $('p-osd-file').value = '';
  $('p-edid-status').textContent = 'Keep embedded EDID';
  $('p-osd-status').textContent = 'Keep existing splash';

  try {
    const rep = await parseImage(state.bytes);
    state.report = rep;
    const chip = rep.mscf ? rep.mscf.targetName : rep.containerKind;
    $('bin-status').textContent = `${file.name} (${chip}, ${rep.fileSize} B)`;
    renderInspectSummary(rep);
    populatePatchForm(rep);
    logLine(`Loaded ${file.name}: ${rep.containerKind}, ${rep.fileSize} B, SHA-256=${rep.fullSha256}`);
  } catch (err) {
    $('bin-status').textContent = `Parse failed: ${err.message}`;
    logLine(`Failed to parse ${file.name}: ${err.message}`);
  }
  updateUI();
}

async function handleEdidFile(file) {
  if (!file) {
    state.edidBytes = null;
    $('p-edid-status').textContent = 'Keep embedded EDID';
    updateUI();
    return;
  }
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const summary = validateReplacementEdid(bytes);
    state.edidBytes = bytes;
    const label = `${summary.manufacturer} 0x${toHex(summary.productCode, 4)} "${summary.monitorName || ''}" (256 B, valid)`;
    $('p-edid-status').textContent = label;
    logLine(`Staged replacement EDID ${file.name}: ${label}`);
  } catch (err) {
    state.edidBytes = null;
    $('p-edid-file').value = '';
    $('p-edid-status').textContent = `Invalid EDID: ${err.message}`;
    logLine(`Invalid EDID ${file.name}: ${err.message}`);
  }
  updateUI();
}

async function handlePatchDownload() {
  if (!state.bytes || !state.report || !state.report.mscf) return;
  try {
    const caps = state.report.mscf.caps;
    const opts = {
      vid: parseOptionalHex16($('p-vid').value),
      pid: parseOptionalHex16($('p-pid').value),
      video_name: $('p-video-name').value,
      audio_name: $('p-audio-name').value,
      serial: $('p-serial').value,
    };
    for (const key of CFG_KEYS) {
      if (key.capRequired && !caps[key.capRequired]) continue;
      if (key.v2Only && caps.sSeries) continue;
      const el = $(`p-${key.name}`);
      if (el) opts[key.name] = parseInt(el.value, 10);
    }
    if (state.edidBytes) {
      opts.edid = state.edidBytes;
    }
    if (state.osdFile) {
      const fit = $('p-osd-fit').value;
      const dither = $('p-osd-dither').checked;
      opts.osdSlot0 = await decodeOsdFile(state.osdFile, { fit, dither });
    }

    const res = await patchFirmwareImage(state.bytes, opts);
    const outName = state.filename
      ? state.filename.replace(/\.bin$/i, '-patched.bin')
      : 'open-ms213x-patched.bin';
    triggerDownload(res.bytes, outName);

    const changeStr = res.changes.length > 0
      ? res.changes.map((c) => `${c.field}: ${c.before} -> ${c.after}`).join('; ')
      : 'no fields changed';
    logLine(
      `Patched ${outName} (${res.fileSize} B, hsum=0x${toHex(res.headerSum, 4)}, csum=0x${toHex(res.codeSum, 4)}, mscf_crc=0x${toHex(res.mscfCrc16, 4)}, SHA-256=${res.report.fullSha256})`
    );
    logLine(`Changes: ${changeStr}`);
  } catch (err) {
    logLine(`Patch failed: ${err.message}`);
  }
}

function init() {
  $('bin-input').addEventListener('change', (ev) => {
    const file = ev.target.files && ev.target.files[0];
    if (file) handleBinLoad(file);
  });
  $('p-edid-file').addEventListener('change', (ev) => {
    const file = ev.target.files && ev.target.files[0];
    handleEdidFile(file || null);
  });
  $('btn-edid-clear').addEventListener('click', () => {
    state.edidBytes = null;
    $('p-edid-file').value = '';
    $('p-edid-status').textContent = 'Keep embedded EDID';
    updateUI();
  });
  $('p-osd-file').addEventListener('change', (ev) => {
    const file = ev.target.files && ev.target.files[0];
    state.osdFile = file || null;
    $('p-osd-status').textContent = file ? `Selected: ${file.name}` : 'Keep existing splash';
    if (file) logLine(`Selected V3b splash image: ${file.name}`);
    updateUI();
  });
  $('btn-osd-clear').addEventListener('click', () => {
    state.osdFile = null;
    $('p-osd-file').value = '';
    $('p-osd-status').textContent = 'Keep existing splash';
    updateUI();
  });
  $('btn-patch').addEventListener('click', handlePatchDownload);
  updateUI();
  logLine('Ready. Load an open-ms213x .bin image to inspect or patch.');
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
}
