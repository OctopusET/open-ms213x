# SPDX-License-Identifier: GPL-2.0-only

build_host = false
ms213x_bin = disabler()
ms213x_bin_path = ''

if not get_option('host').disabled() and cargo_found
  build_host = true
endif

if build_host
  exe_name = host_machine.system() == 'windows' ? 'ms213x.exe' : 'ms213x'
  host_cargo_profile = get_option('cargo_profile')

  ms213x_bin = custom_target(
    'ms213x',
    output: exe_name,
    command: cargo_build_prefix + [
      host_cargo_profile,
      cargo_offline_arg,
      'ms213x',
      '@OUTPUT@',
    ],
    build_by_default: true,
    build_always_stale: true,
    console: true,
    install: true,
    install_dir: get_option('bindir'),
  )
  ms213x_bin_path = meson.current_build_dir() / exe_name

  cargo_test_args = [
    'test',
    '--manifest-path', host_manifest,
    '--target-dir', host_target_dir,
    '--workspace',
  ]
  if host_cargo_profile == 'release'
    cargo_test_args += ['--release']
  endif
  if get_option('cargo_offline')
    cargo_test_args += ['--frozen']
  endif

  test(
    'host-cargo-test',
    cargo,
    args: cargo_test_args,
    env: {'CARGO_TARGET_DIR': host_target_dir},
    depends: [ms213x_bin],
    suite: 'host',
    timeout: 300,
  )
endif
