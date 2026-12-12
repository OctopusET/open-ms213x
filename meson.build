# SPDX-License-Identifier: GPL-2.0-only

project('open-ms213x',
  version: '0.4.2',
  license: 'GPL-2.0-only',
  meson_version: '>= 1.1',
)

py3 = find_program('python3', required: true)
host_manifest = meson.project_source_root() / 'host' / 'Cargo.toml'
host_target_dir = meson.project_build_root() / 'host' / 'target'

cargo_build_py = '''
import os, pathlib, shutil, subprocess, sys, tempfile
cargo, manifest, tdir, prof, offline_arg, bname, out_arg = sys.argv[1:8]
tpath, dst = pathlib.Path(tdir).resolve(), pathlib.Path(out_arg)
env = os.environ.copy()
if not env.get("CARGO_HOME"):
    env.pop("CARGO_HOME", None)
    if not (env.get("HOME") or env.get("USERPROFILE")):
        env["CARGO_HOME"] = str(tpath / "cargo-home")
env["CARGO_TARGET_DIR"] = str(tpath)
cmd = [cargo, "build", "--manifest-path", manifest, "--target-dir", str(tpath), "-p", bname, "--bin", bname]
cmd += ["--release"] if prof == "release" else ([] if prof == "debug" else ["--profile", prof])
if offline_arg == "1" or env.get("CARGO_NET_OFFLINE", "").strip().lower() in ("1", "true", "yes"):
    cmd.append("--frozen")
rc = subprocess.call(cmd, env=env)
if rc != 0:
    raise SystemExit(rc)
pdir = tpath / prof
ext = ".exe" if sys.platform == "win32" else ""
src = pdir / (bname if bname.endswith(".exe") else bname + ext)
if not src.is_file():
    src = pdir / bname
if not (dst.is_file() and src.stat().st_size == dst.stat().st_size and src.read_bytes() == dst.read_bytes()):
    dst.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix="." + dst.name + ".", suffix=".tmp", dir=str(dst.parent))
    os.close(fd)
    try:
        shutil.copy2(src, tmp)
        os.replace(tmp, dst)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise
'''

fwtool_opt = get_option('fwtool')
fwtool_external = disabler()
fwtool_external_found = false
if not get_option('firmware').disabled()
  if fwtool_opt != ''
    fwtool_external = find_program(fwtool_opt, required: true)
    fwtool_external_found = true
  elif get_option('host').disabled()
    sys_fwtool = find_program('ms213x-fwtool', required: false)
    if sys_fwtool.found()
      fwtool_external = sys_fwtool
      fwtool_external_found = true
    endif
  endif
endif

cargo_found = false
cargo_offline_arg = get_option('cargo_offline') ? '1' : '0'
cargo_build_prefix = []
if not get_option('host').disabled() or not get_option('firmware').disabled()
  cargo_req = get_option('host').enabled() or (
    get_option('firmware').enabled() and not fwtool_external_found
  )
  cargo = find_program('cargo', required: cargo_req)
  cargo_found = cargo.found()
  if cargo_found
    cargo_build_prefix = [
      py3, '-c', cargo_build_py,
      cargo.full_path(),
      host_manifest,
      host_target_dir,
    ]
  endif
endif

build_host = false
ms213x_bin = disabler()
ms213x_bin_path = ''

build_firmware = false
selected_variants = []
fw_artifacts_dir = ''
fw_bin_targets = []
fw_stage_target = disabler()

install_udev = get_option('udev').enabled() or (
  get_option('udev').auto() and host_machine.system() == 'linux'
)

subdir('host')
subdir('firmware')
subdir('udev')

test(
  'hw-test-self-test',
  py3,
  args: ['-m', 'ms213x_hwtest', 'self-test'],
  env: {'PYTHONPATH': meson.project_source_root() / 'tools' / 'hw-test'},
  suite: 'tools',
  timeout: 60,
)

if not build_firmware
  fwtool_summary = 'disabled'
elif fwtool_external_found
  fwtool_summary = fwtool_external.full_path()
else
  fwtool_summary = 'cargo (-p ms213x-fwtool)'
endif

summary({
  'host': build_host,
  'firmware': build_firmware,
  'fwtool': fwtool_summary,
  'images': build_firmware ? selected_variants : [],
  'udev': install_udev,
}, section: 'open-ms213x', bool_yn: true)
