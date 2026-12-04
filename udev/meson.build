# SPDX-License-Identifier: GPL-2.0-only

if install_udev
  udevdir = get_option('udevdir')
  if udevdir == ''
    udev_dep = dependency('udev', required: false)
    if udev_dep.found()
      udevdir = udev_dep.get_variable('udevdir', default_value: 'lib/udev')
    else
      udevdir = 'lib/udev'
    endif
  endif

  install_data(
    '71-macrosilicon-ms213x.rules',
    install_dir: udevdir / 'rules.d',
  )
endif
