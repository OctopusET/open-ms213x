# SPDX-License-Identifier: GPL-2.0-only

fs = import('fs')

build_firmware = false
fw_artifacts_dir = meson.current_build_dir() / 'artifacts'
fw_bin_targets = []
fw_stage_target = disabler()

fw_opt = get_option('firmware')
if not fw_opt.disabled() and cargo_found
  fw_req = fw_opt.enabled()
  sdcc = find_program('sdcc', version: '>= 4.6.0', required: fw_req)
  sdas8051 = find_program('sdas8051', required: fw_req)
  sdld = find_program('sdld', required: fw_req)
  sdobjcopy = find_program('sdobjcopy', required: fw_req)

  if sdcc.found() and sdas8051.found() and sdld.found() and sdobjcopy.found()
    sdcc_lib_huge = get_option('sdcc_lib_huge')
    if sdcc_lib_huge == ''
      lib_huge_cands = []
      sdcc_dirs = run_command(
        sdcc,
        '--model-huge',
        '--print-search-dirs',
        check: false,
      )
      if sdcc_dirs.returncode() == 0
        in_libdir = false
        foreach raw_line : sdcc_dirs.stdout().strip().split('\n')
          line = raw_line.strip()
          if line == ''
            continue
          endif
          if line.endswith(':')
            in_libdir = (line == 'libdir:')
            continue
          endif
          if in_libdir
            lib_huge_cands += [line]
          endif
        endforeach
      endif
      lib_huge_cands += [
        fs.parent(fs.parent(sdcc.full_path())) / 'share' / 'sdcc' / 'lib' / 'huge',
        '/usr/share/sdcc/lib/huge',
        '/usr/local/share/sdcc/lib/huge',
      ]
      foreach cand : lib_huge_cands
        if sdcc_lib_huge == '' and fs.is_file(cand / 'mcs51.lib')
          sdcc_lib_huge = cand
        endif
      endforeach
    endif

    if sdcc_lib_huge == ''
      if fw_req
        error('Could not locate SDCC lib/huge directory; pass -Dsdcc_lib_huge=<dir>')
      else
        warning('SDCC lib/huge directory not found; disabling firmware build')
      endif
    else
      build_firmware = true
    endif
  endif
endif

if build_firmware
  fw_tool_profile = get_option('cargo_profile') == 'release' ? 'release' : 'emu'
  fwtool_exe_name = host_machine.system() == 'windows' ? 'ms213x-fwtool.exe' : 'ms213x-fwtool'
  emu_exe_name = host_machine.system() == 'windows' ? 'ms213x-emu.exe' : 'ms213x-emu'

  fwtool_bin = custom_target(
    'ms213x-fwtool',
    output: fwtool_exe_name,
    command: cargo_build_prefix + [
      fw_tool_profile,
      cargo_offline_arg,
      'ms213x-fwtool',
      '@OUTPUT@',
    ],
    build_by_default: true,
    build_always_stale: true,
    console: true,
    install: false,
  )

  emu_bin = custom_target(
    'ms213x-emu',
    output: emu_exe_name,
    command: cargo_build_prefix + [
      fw_tool_profile,
      cargo_offline_arg,
      'ms213x-emu',
      '@OUTPUT@',
    ],
    build_by_default: true,
    build_always_stale: true,
    console: true,
    install: false,
  )

  fw_deps = files(
    'crt/crt_ms213x.asm',
    'crt/crt_ms213xs.asm',
    'include/audio.h',
    'include/board.h',
    'include/cfg.h',
    'include/config.h',
    'include/dwc3.h',
    'include/edid_filter.h',
    'include/hdmi_rx.h',
    'include/hdmi_tx.h',
    'include/hid.h',
    'include/irq.h',
    'include/mjpeg.h',
    'include/ms213x.h',
    'include/osd.h',
    'include/scaler.h',
    'include/spi.h',
    'include/uac.h',
    'include/usb.h',
    'include/usb_desc.h',
    'include/uvc.h',
    'include/video.h',
    'src/audio.c',
    'src/board.c',
    'src/cfg.c',
    'src/cfg_blob.c',
    'src/dwc3.c',
    'src/edid.c',
    'src/edid_filter.c',
    'src/hdmi_rx.c',
    'src/hdmi_tx.c',
    'src/hid.c',
    'src/irq.c',
    'src/main.c',
    'src/mjpeg.c',
    'src/osd.c',
    'src/scaler.c',
    'src/sfr_win.c',
    'src/spi.c',
    'src/uac.c',
    'src/usb.c',
    'src/usb_desc.c',
    'src/uvc.c',
    'src/video.c',
  )

  if build_host
    ms213x_test_env = {'MS213X': ms213x_bin_path}
    ms213x_test_deps = [ms213x_bin]
    ms213x_test_flags = []
  else
    sys_ms213x = find_program('ms213x', required: false)
    if sys_ms213x.found()
      ms213x_test_env = {'MS213X': sys_ms213x.full_path()}
      ms213x_test_deps = []
      ms213x_test_flags = []
    else
      ms213x_test_env = {}
      ms213x_test_deps = []
      ms213x_test_flags = ['--no-ms213x']
    endif
  endif

  variant_specs = {
    'ms2130': {
      'target': 'ms2130', 'banked': 0, 's_series': 0, 'hdmi_tx': 0, 'ext_codec': 0,
      'pid': '0x2130U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': true, 'base_desc': true,
    },
    'ms2131': {
      'target': 'ms2131', 'banked': 0, 's_series': 0, 'hdmi_tx': 1, 'ext_codec': 0,
      'pid': '0x2131U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': true, 'base_desc': true,
    },
    'ms2130s': {
      'target': 'ms2130s', 'banked': 1, 's_series': 1, 'hdmi_tx': 0, 'ext_codec': 0,
      'pid': '0x2132U', 'cpu_mhz': '24U', 'qtab_zigzag': 0,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': true, 'base_desc': true,
    },
    'ms2131s': {
      'target': 'ms2131s', 'banked': 1, 's_series': 1, 'hdmi_tx': 1, 'ext_codec': 1,
      'pid': '0x2133U', 'cpu_mhz': '48U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': true, 'base_desc': true,
    },
    'fosdem-ms2130s': {
      'target': 'ms2130s', 'banked': 1, 's_series': 1, 'hdmi_tx': 0, 'ext_codec': 0,
      'pid': '0x2132U', 'cpu_mhz': '24U', 'qtab_zigzag': 0,
      'nosig': 1, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': false, 'base_desc': true,
    },
    'fosdem-ms2131s-spdif': {
      'target': 'ms2131s', 'banked': 1, 's_series': 1, 'hdmi_tx': 1, 'ext_codec': 1,
      'pid': '0x2133U', 'cpu_mhz': '48U', 'qtab_zigzag': 1,
      'nosig': 1, 'raw_bypass': 0, 'spdif': 1, 'xu': 0, 'osd': 0,
      'default_policy': false, 'base_desc': true,
    },
    'hsdaoh-raw': {
      'target': 'ms2131', 'banked': 0, 's_series': 0, 'hdmi_tx': 1, 'ext_codec': 0,
      'pid': '0x2131U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 3, 'spdif': 0, 'xu': 0, 'osd': 0,
      'default_policy': false, 'base_desc': true,
    },
    'ms2131s-osd': {
      'target': 'ms2131s', 'banked': 1, 's_series': 1, 'hdmi_tx': 1, 'ext_codec': 1,
      'pid': '0x2133U', 'cpu_mhz': '48U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 0, 'osd': 1,
      'default_policy': true, 'base_desc': true,
    },
    'ms2131-xu': {
      'target': 'ms2131', 'banked': 0, 's_series': 0, 'hdmi_tx': 1, 'ext_codec': 0,
      'pid': '0x2131U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 1, 'osd': 0,
      'default_policy': true, 'base_desc': false,
    },
    'ms2131s-xu': {
      'target': 'ms2131s', 'banked': 1, 's_series': 1, 'hdmi_tx': 1, 'ext_codec': 1,
      'pid': '0x2133U', 'cpu_mhz': '48U', 'qtab_zigzag': 1,
      'nosig': 0, 'raw_bypass': 0, 'spdif': 0, 'xu': 1, 'osd': 0,
      'default_policy': true, 'base_desc': false,
    },
  }

  chip_bases = {
    'ms2130': {
      'target': 'ms2130', 'banked': 0, 's_series': 0, 'hdmi_tx': 0, 'ext_codec': 0,
      'pid': '0x2130U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
    },
    'ms2131': {
      'target': 'ms2131', 'banked': 0, 's_series': 0, 'hdmi_tx': 1, 'ext_codec': 0,
      'pid': '0x2131U', 'cpu_mhz': '24U', 'qtab_zigzag': 1,
    },
    'ms2130s': {
      'target': 'ms2130s', 'banked': 1, 's_series': 1, 'hdmi_tx': 0, 'ext_codec': 0,
      'pid': '0x2132U', 'cpu_mhz': '24U', 'qtab_zigzag': 0,
    },
    'ms2131s': {
      'target': 'ms2131s', 'banked': 1, 's_series': 1, 'hdmi_tx': 1, 'ext_codec': 1,
      'pid': '0x2133U', 'cpu_mhz': '48U', 'qtab_zigzag': 1,
    },
  }

  composed_chip = get_option('chip')
  composed_osd_png = get_option('osd_png')
  if composed_chip != 'none'
    base = chip_bases[composed_chip]
    opt_xu = get_option('xu')
    opt_osd = get_option('osd')
    opt_spdif = get_option('spdif')
    opt_nosig = get_option('nosig')
    opt_raw = get_option('raw_bypass')
    opt_out = get_option('output_name').strip()

    if opt_osd and base['s_series'] == 0
      error('-Dosd=true (V3b flash OSD splash) is only supported on S-series chips (ms2130s, ms2131s)')
    endif
    if composed_osd_png != ''
      if not opt_osd
        error('-Dosd_png requires -Dosd=true')
      endif
      if not fs.is_file(composed_osd_png)
        error('-Dosd_png file not found: ' + composed_osd_png)
      endif
      if not build_host and not sys_ms213x.found()
        error('-Dosd_png requires the ms213x host tool (-Dhost=enabled or ms213x in PATH)')
      endif
    endif

    if opt_out != ''
      if opt_out.contains('/') or opt_out.contains('\\') or opt_out.contains('..')
        error('-Doutput_name must be a plain basename without path separators')
      endif
      if opt_out.endswith('.bin')
        opt_out = opt_out.substring(0, -4)
      endif
      composed_name = opt_out
    else
      composed_name = composed_chip
      if opt_xu
        composed_name += '-xu'
      endif
      if opt_osd
        composed_name += '-osd'
      endif
      if opt_spdif
        composed_name += '-spdif'
      endif
      if opt_nosig == 'hold_stream'
        composed_name += '-hold'
      endif
      if opt_raw > 0
        composed_name += '-raw' + opt_raw.to_string()
      endif
    endif

    variant_specs += {
      composed_name: {
        'target': base['target'],
        'banked': base['banked'],
        's_series': base['s_series'],
        'hdmi_tx': base['hdmi_tx'],
        'ext_codec': base['ext_codec'],
        'pid': base['pid'],
        'cpu_mhz': base['cpu_mhz'],
        'qtab_zigzag': base['qtab_zigzag'],
        'nosig': opt_nosig == 'hold_stream' ? 1 : 0,
        'raw_bypass': opt_raw,
        'spdif': opt_spdif ? 1 : 0,
        'xu': opt_xu ? 1 : 0,
        'osd': opt_osd ? 1 : 0,
        'default_policy': opt_nosig == 'colorbar' and opt_raw == 0 and not opt_spdif,
        'base_desc': not opt_xu,
        'osd_png': composed_osd_png,
      },
    }
    selected_variants = [composed_name]
  else
    if get_option('xu') or get_option('osd') or get_option('spdif') or composed_osd_png != '' or get_option('nosig') != 'colorbar' or get_option('raw_bypass') != 0 or get_option('output_name') != ''
      error('Feature options (-Dxu, -Dosd, -Dosd_png, -Dspdif, -Dnosig, -Draw_bypass, -Doutput_name) require -Dchip=<ms2130|ms2131|ms2130s|ms2131s>')
    endif
    selected_variants = get_option('firmware_variants')
  endif

  fw_install_dir = get_option('datadir') / 'open-ms213x' / 'firmware'
  fw_src_dir = meson.current_source_dir()
  fw_exec_py = ['-c', 'import subprocess, sys; raise SystemExit(subprocess.call(sys.argv[1:]))']

  foreach vname : selected_variants
    spec = variant_specs[vname]
    v_work_dir = meson.current_build_dir() / vname
    v_banked = spec['banked'] == 1
    v_target = spec['target']

    v_osd_png = spec.get('osd_png', '')
    fw_base_output = v_osd_png != '' ? (vname + '.base.bin') : (vname + '.bin')

    fw_target = custom_target(
      'fw-' + vname,
      output: fw_base_output,
      depend_files: fw_deps,
      command: [
        fwtool_bin,
        'sdcc-build',
        '--sdcc', sdcc.full_path(),
        '--sdas', sdas8051.full_path(),
        '--sdld', sdld.full_path(),
        '--sdobjcopy', sdobjcopy.full_path(),
        '--sdcc-lib-huge', sdcc_lib_huge,
        '--fw-dir', fw_src_dir,
        '--work-dir', v_work_dir,
        '--output', '@OUTPUT@',
        '--variant', vname,
        '--banked', spec['banked'].to_string(),
        '--s-series', spec['s_series'].to_string(),
        '--hdmi-tx', spec['hdmi_tx'].to_string(),
        '--has-ext-codec', spec['ext_codec'].to_string(),
        '--default-pid', spec['pid'],
        '--cpu-mhz', spec['cpu_mhz'],
        '--qtab-zigzag', spec['qtab_zigzag'].to_string(),
        '--nosig', spec['nosig'].to_string(),
        '--raw-bypass', spec['raw_bypass'].to_string(),
        '--spdif-out', spec['spdif'].to_string(),
        '--spdif-default', spec['spdif'].to_string(),
        '--uvc-xu', spec['xu'].to_string(),
        '--osd', spec['osd'].to_string(),
      ],
      build_by_default: true,
      install: v_osd_png == '' and get_option('install_firmware'),
      install_dir: fw_install_dir,
    )

    if v_osd_png != ''
      ms213x_patch_cmd = build_host ? [ms213x_bin] : [sys_ms213x]
      fw_final_target = custom_target(
        'fw-' + vname + '-osd-patch',
        input: [fw_target],
        output: vname + '.bin',
        depend_files: [v_osd_png],
        command: ms213x_patch_cmd + [
          'patch-fw',
          '@INPUT@',
          '-o', '@OUTPUT@',
          '--osd-png', v_osd_png,
          '--force',
        ],
        build_by_default: true,
        install: get_option('install_firmware'),
        install_dir: fw_install_dir,
      )
      fw_bin_targets += [fw_final_target]
      v_bin_dep = fw_final_target
    else
      fw_bin_targets += [fw_target]
      v_bin_dep = fw_target
    endif

    v_ihx = v_work_dir / (vname + '.ihx')
    v_map = v_work_dir / (vname + '.map')
    v_mem = v_work_dir / (vname + '.mem')
    v_bin = v_osd_png != '' ? (meson.current_build_dir() / (vname + '.bin')) : (v_work_dir / (vname + '.bin'))

    if not v_banked
      v_raw = v_work_dir / (vname + '.raw')

      test(
        'fw-static-' + vname,
        py3,
        args: fw_exec_py + [fwtool_bin, 'check-static'] + ms213x_test_flags + [v_raw, v_map, v_mem, v_bin],
        env: ms213x_test_env,
        depends: [fw_target, fwtool_bin] + ms213x_test_deps,
        suite: 'firmware',
        timeout: 60,
      )

      if spec['default_policy'] and spec['base_desc']
        if v_target == 'ms2131'
          test(
            'fw-m1-' + vname,
            py3,
            args: fw_exec_py + [emu_bin, 'm1', v_raw, v_ihx, v_map],
            depends: [fw_target, emu_bin],
            suite: 'firmware',
            timeout: 300,
          )
          test(
            'fw-m2-' + vname,
            py3,
            args: fw_exec_py + [emu_bin, 'm2', '--fw-dir', fw_src_dir] + ms213x_test_flags + [v_raw, v_ihx, v_map, v_bin],
            env: ms213x_test_env,
            depends: [fw_target, emu_bin] + ms213x_test_deps,
            suite: 'firmware',
            timeout: 300,
          )
          test(
            'fw-m3-' + vname,
            py3,
            args: fw_exec_py + [emu_bin, 'm3', '--target', 'ms2131', '--fw-dir', fw_src_dir, v_raw, v_ihx, v_map, v_bin],
            depends: [fw_target, emu_bin],
            suite: 'firmware',
            timeout: 300,
          )
        else
          test(
            'fw-m3-' + vname,
            py3,
            args: fw_exec_py + [emu_bin, 'm3', '--target', 'ms2130', '--fw-dir', fw_src_dir, v_raw, v_ihx, v_map, v_bin],
            depends: [fw_target, emu_bin],
            suite: 'firmware',
            timeout: 300,
          )
        endif
      endif

      if spec['default_policy']
        test(
          'fw-m4-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'm4', '--target', v_target, '--fw-dir', fw_src_dir, v_raw, v_map, v_bin],
          depends: [fw_target, emu_bin],
          suite: 'firmware',
          timeout: 600,
        )
      endif

      test(
        'fw-cfg-' + vname,
        py3,
        args: fw_exec_py + [emu_bin, 'cfg', '--target', v_target, v_raw, v_map, v_bin],
        depends: [fw_target, emu_bin],
        suite: 'firmware',
        timeout: 300,
      )

      if vname in ['ms2130', 'ms2131']
        test(
          'fw-flash-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'flash', '--target', v_target, v_raw, v_map, v_bin],
          depends: [fw_target, emu_bin],
          suite: 'firmware',
          timeout: 300,
        )
      endif
    else
      v_code = v_work_dir / (vname + '.code')

      test(
        'fw-static-' + vname,
        py3,
        args: fw_exec_py + [fwtool_bin, 'check-static', '--v3'] + ms213x_test_flags + [v_code, v_map, v_bin],
        env: ms213x_test_env,
        depends: [fw_target, v_bin_dep, fwtool_bin] + ms213x_test_deps,
        suite: 'firmware',
        timeout: 60,
      )

      if spec['default_policy'] and spec['base_desc']
        test(
          'fw-m5-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'm5', '--target', v_target, '--fw-dir', fw_src_dir] + ms213x_test_flags + [v_code, v_ihx, v_map, v_bin],
          env: ms213x_test_env,
          depends: [fw_target, emu_bin] + ms213x_test_deps,
          suite: 'firmware',
          timeout: 600,
        )
      endif

      if spec['default_policy']
        test(
          'fw-m4-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'm4', '--v3', '--target', v_target, '--fw-dir', fw_src_dir, v_code, v_map, v_bin],
          depends: [fw_target, emu_bin],
          suite: 'firmware',
          timeout: 600,
        )
      endif

      test(
        'fw-cfg-' + vname,
        py3,
        args: fw_exec_py + [emu_bin, 'cfg', '--v3', '--target', v_target, v_code, v_map, v_bin],
        depends: [fw_target, v_bin_dep, emu_bin],
        suite: 'firmware',
        timeout: 300,
      )

      if vname == 'ms2131s'
        test(
          'fw-codec-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'codec', v_code, v_map, v_bin],
          depends: [fw_target, emu_bin],
          suite: 'firmware',
          timeout: 120,
        )
      endif

      if vname in ['ms2130s', 'ms2131s']
        test(
          'fw-flash-' + vname,
          py3,
          args: fw_exec_py + [emu_bin, 'flash', '--v3', '--target', v_target, v_code, v_map, v_bin],
          depends: [fw_target, emu_bin],
          suite: 'firmware',
          timeout: 300,
        )
      endif
    endif
  endforeach

  stage_cmd = [fwtool_bin, 'stage', '--stamp', '@OUTPUT@', fw_artifacts_dir]
  if fw_bin_targets.length() > 0
    stage_cmd += ['@INPUT@']
  endif
  fw_stage_target = custom_target(
    'firmware-artifacts',
    input: fw_bin_targets,
    output: 'artifacts.stamp',
    command: stage_cmd,
    build_by_default: true,
  )
endif
