project('hostel', 'rust',
  # The only place the version is maintained (see scripts/release.sh)
  version: files('VERSION'),
  meson_version: '>= 1.1.0',
  license: 'MPL-2.0',
)

i18n = import('i18n')
gnome = import('gnome')

application_id = 'me.rueegger.Hostel'

dependency('glib-2.0', version: '>= 2.86')
dependency('gio-2.0', version: '>= 2.86')
dependency('gtk4', version: '>= 4.24')
dependency('libadwaita-1', version: '>= 1.10')
dependency('libvirt', version: '>= 6.0.0')

profile = get_option('profile')
version = meson.project_version()

prefix = get_option('prefix')
bindir = prefix / get_option('bindir')
localedir = prefix / get_option('localedir')
libexecdir = prefix / get_option('libexecdir')
datadir = prefix / get_option('datadir')
pkgdatadir = datadir / meson.project_name()

subdir('linux/data')
subdir('linux/src')
subdir('linux/po')

gnome.post_install(
  glib_compile_schemas: true,
  gtk_update_icon_cache: true,
  update_desktop_database: true,
  update_mime_database: true,
)
