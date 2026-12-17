// SPDX-License-Identifier: GPL-2.0-only
// Minimal Browser HID UI controller for the libre213x flasher.

import { ChipFamily, toHex } from './proto.js';
import { checkTargetIdMatch, validateFlashImage } from './image.js';
import {
  Ms213xDevice,
  WEBHID_FILTERS,
  WEBHID_RECOVERY_FILTERS,
  isWebHidSupported,
  requestMs213xDevice,
} from './webhid.js';
import {
  backupFlash,
  downloadAndVerifyReleaseVariant,
  enterRecovery,
  flashImage,
  loadLocalManifest,
  loadReleaseIndex,
  rebootAfterFlash,
} from './flasher.js';

const $ = (id) => document.getElementById(id);

const state = {
  device: null,
  busy: false,
  imageBytes: null,
  imageName: null,
  imageInfo: null,
  imageError: null,
  imageSource: null, // 'local' | 'release' | null
  releaseIndex: null,
  selectedRelease: null,
  manifest: null,
  loadingRelease: false,
  awaitingRecoveryReconnect: false,
  pendingFlashAfterRecovery: false,
  backupKey: null,
  lastBackupUrl: null,
};

function logLine(msg) {
  const el = $('log');
  if (!el) return;
  const ts = new Date().toISOString().slice(11, 23);
  el.textContent += `[${ts}] ${msg}\n`;
  el.scrollTop = el.scrollHeight;
}

function setProgress(done, total) {
  const el = $('progress');
  if (!el) return;
  el.max = total > 0 ? total : 100;
  el.value = total > 0 ? Math.min(total, done) : 0;
}

function chipKey(info) {
  return `${info.family}:${info.chipId.primaryHex}`;
}

function checkCompat(imgInfo, devInfo) {
  try {
    checkTargetIdMatch(imgInfo, devInfo, false);
    return { ok: true, error: null };
  } catch (err) {
    return { ok: false, error: err.message };
  }
}

function triggerDownload(bytes, filename) {
  if (state.lastBackupUrl) {
    URL.revokeObjectURL(state.lastBackupUrl);
  }
  const blob = new Blob([bytes], { type: 'application/octet-stream' });
  const url = URL.createObjectURL(blob);
  state.lastBackupUrl = url;
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

function formatDeviceLine(dev) {
  const info = dev.info;
  const vidPid = `${toHex(info.vid, 4)}:${toHex(info.pid, 4)}`;
  const mode = dev.isRecoveryMode() ? 'recovery' : 'normal';
  const fw = info.openCfg
    ? `libre213x v${info.openCfg.fwMajor}.${info.openCfg.fwMinor}${info.openCfg2 ? `.${info.openCfg2.fwPatch}` : ''}`
    : 'stock';
  return `${info.model} (${vidPid}, ${mode}, ${fw})`;
}

function updateUI() {
  const btnConnect = $('btn-connect');
  const devStatus = $('device-status');
  const imgStatus = $('image-status');
  const btnFlash = $('btn-flash');
  const btnBackup = $('btn-backup');

  if (!isWebHidSupported()) {
    btnConnect.disabled = true;
    btnFlash.disabled = true;
    btnBackup.disabled = true;
    devStatus.textContent = 'Browser HID is not available here (requires HTTPS or localhost).';
    return;
  }

  btnConnect.disabled = state.busy;
  $('file-input').disabled = state.busy;
  const relRow = $('release-row');
  const relVer = $('release-version');
  const relSelect = $('release-select');
  if (relRow && relVer && relSelect) {
    const hasReleases = Boolean(state.releaseIndex && state.releaseIndex.releases.length > 0);
    relRow.hidden = !hasReleases;
    relVer.disabled = !hasReleases || state.busy || state.loadingRelease;
    relSelect.disabled = !hasReleases || !state.manifest || state.busy || state.loadingRelease;
  }

  if (!state.device) {
    if (state.awaitingRecoveryReconnect) {
      btnConnect.textContent = 'Reconnect recovery device';
      devStatus.textContent = 'Waiting for recovery device (345f:0001)';
    } else {
      btnConnect.textContent = 'Connect';
      devStatus.textContent = 'Not connected';
    }
  } else {
    btnConnect.textContent = 'Connect';
    devStatus.textContent = formatDeviceLine(state.device);
  }

  let compat = { ok: false, error: null };
  if (!state.imageBytes) {
    imgStatus.textContent = '';
  } else if (state.imageError) {
    imgStatus.textContent = `checksum/image FAIL: ${state.imageError}`;
  } else {
    const img = state.imageInfo;
    const chip = img.mscf ? img.mscf.targetName : img.family.toUpperCase();
    let line = `${chip}, ${img.size} B, checksum OK`;
    if (state.device) {
      compat = checkCompat(img, state.device.info);
      if (!compat.ok) {
        line += ` - MISMATCH: ${compat.error}`;
      }
    }
    imgStatus.textContent = line;
  }

  const fwWarn = $('fw-warning');
  if (fwWarn) {
    fwWarn.textContent = '';
    if (state.imageInfo && !state.imageError && !state.imageInfo.mscf) {
      const b = document.createElement('b');
      b.textContent = 'Warning: ';
      fwWarn.appendChild(b);
      fwWarn.appendChild(
        document.createTextNode(
          'Not a libre213x image (no MSCF block). Fine if restoring a stock backup.'
        )
      );
      fwWarn.hidden = false;
    } else {
      fwWarn.hidden = true;
    }
  }

  const supportedChip = Boolean(state.device && state.device.info.family !== ChipFamily.V1);
  btnBackup.disabled = state.busy || !supportedChip;
  btnFlash.disabled = state.busy || !supportedChip || !state.imageInfo || Boolean(state.imageError) || !compat.ok;
}

async function runAutoBackup(device) {
  const res = await backupFlash(device, {
    scope: 'full',
    onProgress: (_phase, done, total) => setProgress(done, total),
    onLog: logLine,
  });
  triggerDownload(res.bytes, res.filename);
  state.backupKey = chipKey(device.info);
  logLine(`Saved backup: ${res.filename} (${res.length} B, SHA-256 ${res.sha256})`);
  return res;
}

async function runRecoveryFlash(device) {
  checkTargetIdMatch(state.imageInfo, device.info, false);

  if (state.backupKey !== chipKey(device.info)) {
    logLine('Backing up full SPI flash before erasing...');
    await runAutoBackup(device);
  }

  const report = await flashImage(device, state.imageBytes, {
    imageName: state.imageName,
    backupCompleted: true,
    onProgress: (_phase, done, total) => setProgress(done, total),
    onLog: logLine,
  });
  setProgress(100, 100);
  logLine(
    `Verified ${report.imageSize} B (${report.sectorsErased} sectors, write=${report.writeMethod}, read=${report.readbackMethod}).`
  );

  state.backupKey = null;
  state.pendingFlashAfterRecovery = false;

  const reboot = await rebootAfterFlash(device, { onLog: logLine });
  state.device = null;
  state.awaitingRecoveryReconnect = false;
  if (reboot.coldReset) {
    logLine('Done. Cold reset sent, booting new firmware.');
  } else {
    logLine('Done. Unplug and replug USB to boot new firmware.');
  }
}

async function handleConnect() {
  if (state.busy || !isWebHidSupported()) return;
  const isRecoveryReconnect = state.awaitingRecoveryReconnect;
  state.busy = true;
  updateUI();

  try {
    let dev = null;
    try {
      const filters = isRecoveryReconnect ? WEBHID_RECOVERY_FILTERS : WEBHID_FILTERS;
      const hidDev = await requestMs213xDevice(filters);
      if (!hidDev) {
        logLine(
          isRecoveryReconnect
            ? 'No recovery device selected.'
            : 'Device selection cancelled.'
        );
        return;
      }

      if (state.device) {
        await state.device.close().catch(() => {});
        state.device = null;
      }

      logLine(`Opening ${toHex(hidDev.vendorId, 4)}:${toHex(hidDev.productId, 4)}...`);
      dev = await Ms213xDevice.openAndProbe(hidDev);
      if (!dev.isRecoveryMode() || state.backupKey !== chipKey(dev.info)) {
        state.backupKey = null;
      }
      state.device = dev;
      state.awaitingRecoveryReconnect = false;
      logLine(
        `Connected: ${formatDeviceLine(dev)} [chip_id=${dev.info.chipId.primaryHex}, framing=${dev.info.framing}]`
      );
      updateUI();
    } catch (err) {
      logLine(`Connection failed: ${err.message}`);
      state.pendingFlashAfterRecovery = false;
      return;
    }

    if (
      state.pendingFlashAfterRecovery &&
      dev.isRecoveryMode() &&
      state.imageBytes &&
      state.imageInfo &&
      !state.imageError
    ) {
      try {
        setProgress(0, 100);
        logLine('Resuming flash in recovery mode...');
        await runRecoveryFlash(dev);
      } catch (err) {
        logLine(`Flash failed: ${err.message}`);
        state.pendingFlashAfterRecovery = false;
      }
    } else {
      state.pendingFlashAfterRecovery = false;
    }
  } finally {
    state.busy = false;
    updateUI();
  }
}

async function loadReleaseVariant(variant) {
  if (!variant || !state.selectedRelease) return;
  const relSelect = $('release-select');
  const relStatus = $('release-status');
  if (relSelect) relSelect.value = variant.file;
  state.loadingRelease = true;
  if (relStatus) relStatus.textContent = `loading ${variant.file}...`;
  updateUI();

  try {
    const res = await downloadAndVerifyReleaseVariant(variant, {
      baseUrl: state.selectedRelease.baseUrl,
    });
    state.imageBytes = res.bytes;
    state.imageName = variant.file;
    state.imageInfo = res.info;
    state.imageError = null;
    state.imageSource = 'release';
    state.pendingFlashAfterRecovery = false;
    if (relStatus) relStatus.textContent = `SHA-256 OK (${state.selectedRelease.tag})`;
    logLine(
      `Loaded release ${state.selectedRelease.tag}/${variant.file}: ${res.info.size} B, SHA-256 verified (${res.sha256})`
    );
  } catch (err) {
    state.imageBytes = null;
    state.imageName = variant.file;
    state.imageInfo = null;
    state.imageError = err.message;
    state.imageSource = 'release';
    if (relStatus) relStatus.textContent = 'verify failed';
    logLine(`Release load failed (${state.selectedRelease.tag}/${variant.file}): ${err.message}`);
  } finally {
    state.loadingRelease = false;
    updateUI();
  }
}

function populateVariantSelect(manifest) {
  const relSelect = $('release-select');
  if (!relSelect) return;
  relSelect.textContent = '';
  const placeholder = document.createElement('option');
  placeholder.value = '';
  placeholder.textContent = '-- select image --';
  relSelect.appendChild(placeholder);
  if (!manifest) return;
  for (const v of manifest.variants) {
    const opt = document.createElement('option');
    opt.value = v.file;
    opt.textContent = `${v.file} (${v.size ? `${v.size} B` : v.variant})`;
    relSelect.appendChild(opt);
  }
}

async function selectReleaseEntry(entry, clearLoaded = true) {
  const relStatus = $('release-status');
  state.selectedRelease = entry;
  state.manifest = null;
  if (clearLoaded && state.imageSource === 'release') {
    state.imageBytes = null;
    state.imageName = null;
    state.imageInfo = null;
    state.imageError = null;
    state.imageSource = null;
    state.pendingFlashAfterRecovery = false;
  }
  populateVariantSelect(null);
  if (!entry) {
    if (relStatus) relStatus.textContent = '';
    updateUI();
    return;
  }
  state.loadingRelease = true;
  if (relStatus) relStatus.textContent = `loading ${entry.tag}...`;
  updateUI();
  try {
    const manifest = entry.manifest || await loadLocalManifest({ url: entry.manifestUrl });
    if (!manifest || manifest.variants.length === 0) {
      throw new Error(`No variants in ${entry.tag}`);
    }
    entry.manifest = manifest;
    state.manifest = manifest;
    populateVariantSelect(manifest);
    if (relStatus) relStatus.textContent = `${manifest.variants.length} images`;
    logLine(`Loaded release ${entry.tag} (${manifest.variants.length} images).`);
  } catch (err) {
    if (relStatus) relStatus.textContent = 'manifest unavailable';
    logLine(`Release manifest load failed (${entry.tag}): ${err.message}`);
  } finally {
    state.loadingRelease = false;
    updateUI();
  }
}

async function initReleases() {
  const relVer = $('release-version');
  try {
    const idx = await loadReleaseIndex();
    if (!idx || idx.releases.length === 0) {
      updateUI();
      return;
    }
    state.releaseIndex = idx;
    if (relVer) {
      relVer.textContent = '';
      for (const r of idx.releases) {
        const opt = document.createElement('option');
        opt.value = r.tag;
        opt.textContent = r.tag === idx.latest ? `${r.tag} (latest)` : r.tag;
        relVer.appendChild(opt);
      }
      relVer.value = idx.releases[0].tag;
    }
    await selectReleaseEntry(idx.releases[0], false);
  } catch (err) {
    logLine(`Release index unavailable: ${err.message}`);
    updateUI();
  }
}

async function handleFileChange(file) {
  if (!file) return;
  const relSelect = $('release-select');
  const relStatus = $('release-status');
  if (relSelect) relSelect.value = '';
  if (relStatus && state.manifest) relStatus.textContent = `${state.manifest.tag} (local file override)`;
  state.imageBytes = new Uint8Array(await file.arrayBuffer());
  state.imageName = file.name;
  state.imageInfo = null;
  state.imageError = null;
  state.imageSource = 'local';
  state.pendingFlashAfterRecovery = false;

  try {
    state.imageInfo = await validateFlashImage(state.imageBytes);
    const chip = state.imageInfo.mscf ? state.imageInfo.mscf.targetName : state.imageInfo.family.toUpperCase();
    logLine(
      `Loaded ${file.name}: ${chip}, ${state.imageInfo.size} B (${state.imageInfo.containerKind}), checksum OK, SHA-256=${state.imageInfo.sha256}`
    );
  } catch (err) {
    state.imageError = err.message;
    logLine(`Image check failed (${file.name}): ${err.message}`);
  }
  updateUI();
}

async function handleFlash() {
  if (!state.device || !state.imageBytes || !state.imageInfo || state.imageError || state.busy) {
    return;
  }
  state.busy = true;
  setProgress(0, 100);
  updateUI();

  try {
    checkTargetIdMatch(state.imageInfo, state.device.info, false);

    if (!state.device.isRecoveryMode()) {
      if (state.backupKey !== chipKey(state.device.info)) {
        try {
          logLine('Backing up full SPI flash before entering recovery...');
          await runAutoBackup(state.device);
        } catch (err) {
          if (err.code === 'SPI_GATED') {
            logLine('SPI gated in normal mode, backup will run in recovery mode.');
          } else {
            throw err;
          }
        }
      }

      await enterRecovery(state.device, { onLog: logLine });
      state.device = null;
      state.awaitingRecoveryReconnect = true;
      state.pendingFlashAfterRecovery = true;
      logLine('Wait ~1s, then click "Reconnect recovery device".');
      return;
    }

    await runRecoveryFlash(state.device);
  } catch (err) {
    logLine(`Flash failed: ${err.message}`);
    state.pendingFlashAfterRecovery = false;
  } finally {
    state.busy = false;
    updateUI();
  }
}

async function handleBackupOnly() {
  if (!state.device || state.busy) return;
  state.busy = true;
  setProgress(0, 100);
  updateUI();

  try {
    await runAutoBackup(state.device);
    setProgress(100, 100);
  } catch (err) {
    logLine(`Backup failed: ${err.message}`);
  } finally {
    state.busy = false;
    updateUI();
  }
}

function init() {
  if (isWebHidSupported()) {
    navigator.hid.addEventListener('disconnect', (ev) => {
      if (state.device && ev.device === state.device.transport.device && !state.busy) {
        logLine(`Device disconnected (${toHex(ev.device.vendorId, 4)}:${toHex(ev.device.productId, 4)}).`);
        state.device = null;
        state.pendingFlashAfterRecovery = false;
        updateUI();
      }
    });
  }

  $('btn-connect').addEventListener('click', handleConnect);
  $('btn-flash').addEventListener('click', handleFlash);
  $('btn-backup').addEventListener('click', handleBackupOnly);
  $('file-input').addEventListener('change', (ev) => {
    const file = ev.target.files && ev.target.files[0];
    if (file) handleFileChange(file);
  });
  const relVer = $('release-version');
  if (relVer) {
    relVer.addEventListener('change', (ev) => {
      const tag = ev.target.value;
      if (!state.releaseIndex) return;
      const entry = state.releaseIndex.releases.find((r) => r.tag === tag) || null;
      selectReleaseEntry(entry, true);
    });
  }
  const relSelect = $('release-select');
  if (relSelect) {
    relSelect.addEventListener('change', (ev) => {
      const file = ev.target.value;
      if (!file) {
        if (state.imageSource === 'release') {
          state.imageBytes = null;
          state.imageName = null;
          state.imageInfo = null;
          state.imageError = null;
          state.imageSource = null;
          updateUI();
        }
        return;
      }
      if (!state.manifest) return;
      const v = state.manifest.variants.find((x) => x.file === file);
      if (v) loadReleaseVariant(v);
    });
  }

  updateUI();
  initReleases();
  if (isWebHidSupported()) {
    logLine('Ready.');
  }
}

if (typeof document !== 'undefined') {
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
}
