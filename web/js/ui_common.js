// SPDX-License-Identifier: GPL-2.0-only
// Shared DOM helpers for libre213x browser tools.

import { toHex } from './proto.js';
import { OSD_LOGO_RAW_LEN, encodeOsd4bppFromRgba } from './image.js';
import { loadLocalManifest, loadReleaseIndex } from './flasher.js';

let lastDownloadUrl = null;

export function logLine(msg) {
  const el = document.getElementById('log');
  if (!el) return;
  const ts = new Date().toISOString().slice(11, 23);
  el.textContent += `[${ts}] ${msg}\n`;
  el.scrollTop = el.scrollHeight;
}

export function triggerDownload(bytes, filename) {
  if (lastDownloadUrl) {
    URL.revokeObjectURL(lastDownloadUrl);
  }
  const blob = new Blob([bytes], { type: 'application/octet-stream' });
  const url = URL.createObjectURL(blob);
  lastDownloadUrl = url;
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
}

export function formatDeviceLine(dev, { includeSource = false } = {}) {
  const info = dev.info;
  const vidPid = `${toHex(info.vid, 4)}:${toHex(info.pid, 4)}`;
  const mode = dev.isRecoveryMode() ? 'recovery' : 'normal';
  let fw = 'stock';
  if (info.openCfg) {
    const patch = info.openCfg2 ? `.${info.openCfg2.fwPatch}` : '';
    const src = includeSource ? ` (${info.openCfg.cfgSource})` : '';
    fw = `libre213x v${info.openCfg.fwMajor}.${info.openCfg.fwMinor}${patch}${src}`;
  }
  return `${info.model} (${vidPid}, ${mode}, ${fw})`;
}

export async function decodeImageFileToOsd4bpp(
  file,
  { fit = 'contain', dither = false, exactRawLen = false } = {}
) {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const isPng =
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4E &&
    bytes[3] === 0x47;
  if (!isPng && file.name.toLowerCase().endsWith('.bin')) {
    if (exactRawLen) {
      if (bytes.length !== OSD_LOGO_RAW_LEN) {
        throw new Error(`Raw OSD bitmap must be exactly ${OSD_LOGO_RAW_LEN} bytes (got ${bytes.length})`);
      }
    } else if (bytes.length === 0 || bytes.length > OSD_LOGO_RAW_LEN) {
      throw new Error(`Raw OSD file must be 1..=${OSD_LOGO_RAW_LEN} bytes (got ${bytes.length})`);
    }
    return { raw4bpp: bytes, desc: `raw 4bpp (${bytes.length} B)` };
  }
  const bmp = await createImageBitmap(file);
  try {
    const canvas = document.createElement('canvas');
    canvas.width = bmp.width;
    canvas.height = bmp.height;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(bmp, 0, 0);
    const imgData = ctx.getImageData(0, 0, bmp.width, bmp.height);
    const raw4bpp = encodeOsd4bppFromRgba(bmp.width, bmp.height, imgData.data, { fit, dither });
    return { raw4bpp, desc: `${bmp.width}x${bmp.height} -> 260x77 4bpp (fit=${fit}, dither=${dither})` };
  } finally {
    if (typeof bmp.close === 'function') bmp.close();
  }
}

function appendInlineMd(parent, text) {
  const re = /(`[^`]+`|\*\*[^*]+\*\*|https?:\/\/[^\s<>)]+)/g;
  let last = 0;
  let m;
  while ((m = re.exec(text)) !== null) {
    if (m.index > last) {
      parent.appendChild(document.createTextNode(text.slice(last, m.index)));
    }
    const tok = m[0];
    if (tok.startsWith('`')) {
      const code = document.createElement('code');
      code.textContent = tok.slice(1, -1);
      parent.appendChild(code);
    } else if (tok.startsWith('**')) {
      const b = document.createElement('b');
      b.textContent = tok.slice(2, -2);
      parent.appendChild(b);
    } else {
      const clean = tok.replace(/[.,;:]+$/, '');
      const trail = tok.slice(clean.length);
      const a = document.createElement('a');
      a.href = clean;
      a.textContent = clean;
      parent.appendChild(a);
      if (trail) parent.appendChild(document.createTextNode(trail));
    }
    last = re.lastIndex;
  }
  if (last < text.length) {
    parent.appendChild(document.createTextNode(text.slice(last)));
  }
}

function splitTableRow(line) {
  return line.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map((s) => s.trim());
}

export function renderReleaseNotes(container, entry) {
  if (!container) return;
  container.textContent = '';
  if (!entry || !entry.notes || !entry.notes.trim()) {
    container.hidden = true;
    return;
  }
  container.appendChild(document.createElement('hr'));
  const h2 = document.createElement('h2');
  h2.appendChild(document.createTextNode('Release notes: '));
  if (entry.url && /^https:\/\//.test(entry.url)) {
    const a = document.createElement('a');
    a.href = entry.url;
    a.textContent = entry.tag;
    h2.appendChild(a);
  } else {
    h2.appendChild(document.createTextNode(entry.tag));
  }
  container.appendChild(h2);

  const lines = entry.notes.replace(/\r\n/g, '\n').split('\n');
  let i = 0;
  while (i < lines.length) {
    const line = lines[i].trim();
    if (!line) { i++; continue; }

    const hm = line.match(/^(#{1,4})\s+(.+)$/);
    if (hm) {
      const tag = hm[1].length <= 2 ? 'h3' : 'h4';
      const el = document.createElement(tag);
      appendInlineMd(el, hm[2]);
      container.appendChild(el);
      i++;
      continue;
    }

    if (
      line.startsWith('|') &&
      i + 1 < lines.length &&
      /^\|?[\s:-]+\|[\s|:-]+$/.test(lines[i + 1].trim())
    ) {
      const tbl = document.createElement('table');
      tbl.setAttribute('border', '1');
      tbl.setAttribute('cellpadding', '4');
      tbl.setAttribute('cellspacing', '0');
      const headTr = document.createElement('tr');
      for (const cell of splitTableRow(line)) {
        const th = document.createElement('th');
        appendInlineMd(th, cell);
        headTr.appendChild(th);
      }
      tbl.appendChild(headTr);
      i += 2;
      while (i < lines.length && lines[i].trim().startsWith('|')) {
        const tr = document.createElement('tr');
        for (const cell of splitTableRow(lines[i])) {
          const td = document.createElement('td');
          appendInlineMd(td, cell);
          tr.appendChild(td);
        }
        tbl.appendChild(tr);
        i++;
      }
      container.appendChild(tbl);
      continue;
    }

    if (/^[-*]\s+/.test(line)) {
      const ul = document.createElement('ul');
      while (i < lines.length && /^[-*]\s+/.test(lines[i].trim())) {
        const li = document.createElement('li');
        appendInlineMd(li, lines[i].trim().replace(/^[-*]\s+/, ''));
        ul.appendChild(li);
        i++;
      }
      container.appendChild(ul);
      continue;
    }

    const para = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^#{1,4}\s+/.test(lines[i].trim()) &&
      !lines[i].trim().startsWith('|') &&
      !/^[-*]\s+/.test(lines[i].trim())
    ) {
      para.push(lines[i].trim());
      i++;
    }
    const p = document.createElement('p');
    appendInlineMd(p, para.join(' '));
    container.appendChild(p);
  }
  container.hidden = false;
}

export function createReleasePicker({ state, updateUI, onClearLoaded }) {
  function populateVariantSelect(manifest) {
    const relSelect = document.getElementById('release-select');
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
    const relStatus = document.getElementById('release-status');
    state.selectedRelease = entry;
    state.manifest = null;
    if (clearLoaded && onClearLoaded) onClearLoaded();
    populateVariantSelect(null);
    renderReleaseNotes(document.getElementById('release-notes'), entry);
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
    const relVer = document.getElementById('release-version');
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

  return { populateVariantSelect, selectReleaseEntry, initReleases };
}
