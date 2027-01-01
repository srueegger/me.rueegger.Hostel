# Hostel – Plan (Phase 1: Analyse und Plan)

Stand: 2026-12-17

Hostel ist ein natives Frontend für virtuelle Maschinen, ähnlich wie GNOME Boxes,
aber mit mehr Einstellungen. Es gibt Hostel auf zwei Plattformen:

- **Linux:** Rust, GTK4 und libadwaita, mit libvirt und QEMU/KVM als Backend
- **macOS:** Swift und SwiftUI, mit Virtualization.framework als Backend

Hostel ist kein eigener Hypervisor.

---

## 1. Getroffene Entscheidungen

| # | Thema | Entscheidung |
|---|-------|--------------|
| D1 | App-ID | `me.rueegger.Hostel` (Flatpak-ID und Bundle Identifier, mit grossem H) |
| D2 | Lizenz | **MPL-2.0**: Copyleft pro Datei. Eine spätere Pro-Version mit eigenen, geschlossenen Modulen ist möglich. Die Lizenz verträgt sich mit Flathub, dem Mac App Store und allen Abhängigkeiten (LGPL, MIT, MPL). |
| D3 | Konventionen | Wo sich Cargo und Boot Mate unterscheiden, gilt **die Variante von Cargo** (siehe Abschnitt 2). |
| D4 | Commits | Englisch, Conventional Commits (`feat(linux): …`, `fix(macos): …`), ohne jeden Hinweis auf KI |
| D5 | Versionen | GNOME-Schema. Erste Release **51.0**, Bugfixes 51.1, 51.2, Vorabversionen 51.alpha, 51.beta, 51.rc. Linux und macOS tragen dieselbe Nummer. |
| D6 | Linux-Tests | UI, Build und Systemcheck laufen in der Multipass-VM auf dem Mac. Echte Gast-VMs (mit KVM) laufen auf einem eigenen Linux-Rechner, den Samuel gerade einrichtet. Ab Phase 4 kommen dafür Skripte nach dem Muster `scripts/vm-*.sh`. **Nachtrag 2027-01-01:** Entwickelt und getestet wird jetzt direkt auf einem Linux-Rechner mit GNOME 51 und KVM (`scripts/build.sh`, `test.sh`, `run.sh`, `flatpak.sh`); die Linux-Version hat Vorrang, Phase 5 (macOS) ruht so lange. |
| D7 | macOS-Backend | Virtualization.framework, mit Fokus auf Apple Silicon |
| D9 | macOS-Mindestversion | **macOS 27**, nur Apple Silicon (arm64). Keine `#available`-Weichen für ältere Systeme. |
| D10 | Konfigurationsformat | **Ein** versioniertes JSON-Format (`config.json` pro VM) ist auf beiden Plattformen die einzige Quelle. Daraus erzeugt Hostel die native Konfiguration: libvirt-Domain-XML auf Linux, `VZVirtualMachineConfiguration` auf macOS. |
| D11 | Anzeige (Linux) | **Eigenes GTK4-Widget in Hostel** auf Basis von `spice-client-glib` (Protokoll, frei von GTK). spice-gtk wird nicht portiert, nur das Widget neu geschrieben. rdw4-spice dient im Prototyp nur zum Vergleich. |
| D12 | Flatpak-Backend | **Hybrid:** Die App bringt libvirt, QEMU, edk2, swtpm und passt mit und läuft ohne Einrichtung auf `qemu:///session` im Sandbox. Optional spricht sie über `--filesystem=/run/libvirt` mit dem `qemu:///system` des Hosts. Rechte: `kvm`, `dri`, `usb`; kein `--device=all`, kein `--filesystem=host`. |
| D13 | Gemeinsamer Kern | **Rust-Kern `hostel-core`** in `shared/core/` (Format, Migration, Validierung, Standardwerte, OS-Erkennung aus der osinfo-db, Erzeugung des libvirt-XML), auf macOS über UniFFI (`macos/ffi/`), aufgebaut wie bei Cargo. Der Kern bleibt frei von GTK, GLib, gettext, UniFFI und Apple-Frameworks. |
| D14 | Speicherort der VMs | Ein Ordner pro VM. Standard: `<Hostel-Datenordner>/machines/<id>/`; im Assistenten ist ein anderer Ordner wählbar (im Flatpak über den Dateiauswahl-Dialog). Eine Bibliothek (`library.json` im Datenordner) listet, wo jede VM liegt. |
| D15 | Laufende VMs beim Schliessen | Laufen im Hintergrund weiter und erscheinen beim nächsten Öffnen wieder. |
| D16 | Diskformat (Linux) | qcow2. Der Export auf den Mac wandelt in Raw um. |
| D17 | Snapshots (Linux) | Externe libvirt-Snapshots inklusive Arbeitsspeicher (funktioniert mit UEFI und TPM). |
| D18 | Transport von VMs | Jede VM ist ein **Paket-Ordner `Name.hostel`** (macOS: Dokumentpaket, erscheint als eine Datei; Linux: Ordner mit Endung), in dem sie direkt läuft. Zusätzlich **Export/Import als eine Datei `Name.hostel-export`** (komprimiertes Archiv). Austauschbar zwischen Linux und Mac sind nur VMs derselben Architektur (Apple Silicon: nur ARM-Gäste); Hostel prüft das beim Import. |
| D8 | Verteilung | Linux: Flatpak über `flatpak.rueegger.dev`, so gebaut, dass später Flathub möglich ist. macOS: vorerst nur lokaler Xcode-Build. |

---

## 2. Was aus Cargo und Boot Mate übernommen wird

Die Hauptvorlage ist **Cargo** (`~/Projects/me.rueegger.cargo`). Es ist das neuere Projekt
und hat bereits einen toolkit-freien Rust-Kern mit nativer macOS-App.

**Build und Struktur**
- Meson als äusseres Buildsystem und ein Cargo-Workspace. Meson ruft `cargo build` über ein
  `custom_target` auf, mit `--target-dir` im Meson-Build-Verzeichnis.
- `meson.options` mit `profile` (`debug`/`release`) und `meson_version >= 1.1`
- `src/config.rs` liest `APP_ID`, `GETTEXT_PACKAGE`, `LOCALEDIR` und `PKGDATADIR` über `env!()`.
  Meson setzt die Werte, ausserhalb von Meson setzen sie die Testskripte und die CI.
- Die GResource wird über `gnome.compile_resources` erzeugt und per
  `gio::resources_register_include!` aus `OUT_DIR` eingebunden.
- Die Meson-Tests prüfen die Desktop-Datei (`desktop-file-validate`), das Schema
  (`glib-compile-schemas --strict --dry-run`) und die Metainfo (`appstreamcli validate --no-net`).

**Flatpak**
- YAML-Manifest `me.rueegger.Hostel.yml`, `runtime-version: '51'`, `org.freedesktop.Sdk.Extension.rust-stable`
- Es wird offline gebaut (`CARGO_NET_OFFLINE`). Ein committetes `cargo-sources.json`
  wird mit `flatpak-cargo-generator.py` erzeugt (`scripts/sources.sh`).
- `skip:` hält Build-Ausgaben und `macos/` aus der Quellkopie heraus.

**CI und Veröffentlichung** (`.github/workflows/flatpak.yml`, aus Cargo übernommen)
- Jeder Push und jeder PR: Tests in `ubuntu:26.10` und eine Prüfung, dass der Kern frei von GTK bleibt.
  Dazu Flatpak-Builds für x86_64 und aarch64 (`flatpak-github-actions:gnome-51`) und ein macOS-Job.
- Bei einem Tag `v*` wird veröffentlicht, mit Freigabe über das Environment `flatpak-publish`.
  Der Job holt das Repo vom Server und signiert mit GPG (`A597D880…A409`). Danach folgt
  `build-update-repo`, und `rsync` lädt in drei Stufen hoch. Das Repository auf dem
  Server wird mit Cargo und Boot Mate geteilt, Branch `stable`.
- Die Secrets werden nie gelesen oder ausgegeben.

**Daten, Metainfo, Icons**
- In `data/` liegen `.desktop.in` (`DBusActivatable=true`), `.metainfo.xml.in` (Entwickler-ID
  `me.rueegger`, Branding-Farben hell/dunkel, OARS 1.1, Releases, Screenshots), `gschema.xml`,
  `.service.in` und `style.css`.
- Icons: `scalable/apps` und `symbolic/apps`
- Der About-Dialog kommt aus `adw::AboutDialog::from_appdata(…)`, die Version wird ohne `.0` angezeigt.

**Übersetzungen**
- Linux: `po/` mit `LINGUAS` (`de en`), `POTFILES` und `i18n.gettext(preset: 'glib')`.
  Die Locale-Auflösung in `main.rs` erfolgt wie in Cargo, inklusive Tests.
- macOS: `Localizable.xcstrings` und `de.lproj/InfoPlist.strings`
- Quellsprache ist Englisch, Deutsch ist von Anfang an vollständig.

**macOS**
- XcodeGen (`macos/project.yml`) statt eines eingecheckten `.xcodeproj`
- Ein Pre-Build-Skript baut die Rust-FFI-Bibliothek und erzeugt die Swift-Bindings in `macos/Generated/` (ignoriert).
- `scripts/mac-setup.sh` richtet rustup und xcodegen ein, `scripts/mac-build.sh` erzeugt den Release-ZIP.

**Release**
- `scripts/release.sh X.Y "Changelog"` (Python, läuft auf dem Mac) synchronisiert alle
  Versionsangaben (siehe Abschnitt 6).
- Release-Branches heissen `release-X.Y`, Tags `vX.Y`.

**Doku**
- `README.md` im Stil von Cargo, `CLAUDE.md` mit Entwicklungsnotizen und `TECSTUFF.md` für Details
- GitHub Pages aus `docs/`, zweisprachig, hell/dunkel

**Bewusst nicht übernommen**
- Edition 2021 (Cargo). Hostel nutzt **Edition 2024**.
- Distrobox-Skripte aus Boot Mate. Die Multipass-VM und der KVM-Testrechner ersetzen sie.
- FlatPark-Paket. Es ist für Hostel nicht geplant; Flathub folgt später.

---

## 3. Aktuelle Versionen (online geprüft am 2026-12-17)

| Abhängigkeit | Version | Bemerkung |
|---|---|---|
| org.gnome.Platform/Sdk | **51** (Tag 51.2) | GTK **4.24.2**, libadwaita **1.10.0**, freedesktop SDK 26.08 |
| rust-stable-Extension | 26.08 | |
| Rust | **1.100.1**, Edition 2024 | |
| `gtk4` | **0.11.5**, Feature `v4_24` | MSRV 1.92 |
| `libadwaita` | **0.9.2**, Feature `v1_10` | |
| `glib` / `gio` | **0.22.11** | |
| `gettext-rs` | **0.9.0** | `gettext-system` |
| `virt` | **0.5.0** | offizielle libvirt-Bindings, braucht libvirt ≥ 6.0 über pkg-config |
| `uniffi` | **0.33.0** | macOS-Brücke (D13) |
| `serde` / `serde_json` / `toml` | 1.0.230 / 1.0.157 / 1.2.3 | |
| `thiserror` / `async-channel` | 2.0.21 / 2.5.0 | |
| Xcode | **27.3** | Swift **6.4**, SDK macOS 27.3 |
| spice-gtk / gtk-vnc | 0.43 / 1.6.1 | **nur GTK3**, siehe Risiko R1 |
| rdw (rdw4, rdw4-spice, rdw4-vnc) | 0.1.0, nur in Git | einziger fertiger GTK4-Weg, siehe Phase 3 |
| `libosinfo` (Crate) | 0.1.1 | unreif, siehe E5 |

Vor jedem Eintrag ins Manifest oder in `Cargo.toml` werden die Versionen noch einmal geprüft.

---

## 4. Repository-Struktur (Vorschlag)

```
me.rueegger.Hostel/
├── Cargo.toml                  # Workspace: linux, shared/core, macos/ffi
├── Cargo.lock, cargo-sources.json, flatpak-cargo-generator.py
├── me.rueegger.Hostel.yml      # Flatpak-Manifest (Root, damit `path: .` alles sieht)
├── meson.build, meson.options  # Meson-Projekt (Quellen in linux/)
├── build-aux/flatpak/          # Patches für das Flatpak
├── VERSION                     # einzige Quelle der Versionsnummer (siehe 6)
├── LICENSE                     # MPL-2.0
├── README.md, CLAUDE.md, TECSTUFF.md
├── linux/                      # GNOME-App (Meson-Projekt)
│   ├── Cargo.toml (Crate `hostel`), build.rs
│   ├── src/                    # application, window, pages/, backend/ (libvirt), display/
│   ├── data/                   # desktop, metainfo, gschema, ui/, icons/
│   └── po/
├── macos/
│   ├── project.yml             # XcodeGen
│   ├── Hostel/                 # SwiftUI-App
│   ├── HostelTests/
│   └── ffi/                    # UniFFI-Brücke (D13)
├── shared/
│   ├── FEATURES.md             # Feature-Matrix, immer aktuell
│   ├── schema/                 # versioniertes VM-Konfigurationsformat + Beispiele/Fixtures
│   ├── core/                   # Rust-Kern hostel-core (D13)
│   └── docs/                   # plattformübergreifende Doku (Format, Gast-Integration)
├── scripts/                    # vm-*.sh, mac-*.sh, release.sh
├── docs/                       # PLAN.md, GitHub Pages
└── .github/workflows/
```

Umgesetzt in Phase 2: Meson liegt im Root (wie bei Cargo), die Quellen der GNOME-App in
`linux/{src,data,po}`. Flatpak-Patches liegen in `build-aux/flatpak/`.

---

## 5. Architektur

### 5.1 Linux

- **UI:** `adw::Application` mit `AdwNavigationSplitView` (VM-Liste | Detail), `AdwNavigationView`
  für den Assistenten und `AdwPreferencesDialog` für die erweiterten Einstellungen. Der Systemcheck ist eine
  eigene `AdwNavigationPage` mit `AdwActionRow`/`AdwExpanderRow` pro Check, Statussymbol
  und einem Befehl zum Kopieren (`gdk::Clipboard`). Es werden nur nicht veraltete APIs von GTK 4.24
  und libadwaita 1.10 verwendet.
- **libvirt:** Das Crate `virt` ist blockierend. Alle Aufrufe laufen deshalb in einem eigenen
  Backend-Thread mit eigenem libvirt-Event-Loop (`virEventRegisterDefaultImpl`) für
  Domain-Events (Start, Stopp, Pause). Die Ergebnisse gehen über `async-channel` an den
  GTK-Hauptloop (`glib::spawn_future_local`). Das ist dasselbe Muster wie die Brücke zwischen Tokio und GTK in Cargo.
- **Verbindungen:** standardmässig `qemu:///session`, optional `qemu:///system` des Hosts (D12).
- **Datenhaltung:** Die Quelle ist `config.json` der VM (D10). Hostel erzeugt daraus vor dem
  Start bzw. nach jeder Änderung das libvirt-Domain-XML und definiert die Domain neu. Im XML
  stehen unter `<metadata>` (Namespace `https://rueegger.me/hostel/1`) nur die VM-ID und ein
  Hash des erzeugten XML. Weicht das XML von libvirt vom Hash ab (Änderung mit `virsh` oder
  virt-manager), fragt Hostel, ob es die Änderung übernehmen oder überschreiben soll.
- **Systemcheck:** Alle Checks werden ohne Root-Rechte gelesen. Geprüft werden `/proc/cpuinfo` (vmx/svm), `/dev/kvm`,
  `/sys/module/kvm_*/parameters/nested`, `/proc/modules` (vbox*), IOMMU-Gruppen unter
  `/sys/kernel/iommu_groups`, die Gruppen über `getgroups`, der Verbindungstest über libvirt
  und die Flatpak-Rechte aus `/.flatpak-info`.

### 5.2 macOS

- **UI:** SwiftUI-App mit `NavigationSplitView`, einem Assistenten als Sheet, der Anzeige über
  `VZVirtualMachineView` (in `NSViewRepresentable`) und dem Systemcheck als eigener Ansicht.
- **VMs:** Hostel erzeugt aus `config.json` die `VZVirtualMachineConfiguration` (D10). Ein Bundle pro VM in `~/Library/Application Support/Hostel/VMs/<name>.hostelvm/`
  mit `config.json` (gemeinsames Format), `disk.img` (Raw, sparse), `efi-vars` und
  `machine-identifier`.
- **Integrationen:** Zwischenablage über `VZSpiceAgentPortAttachment` (macOS 13+), geteilte Ordner
  über `VZVirtioFileSystemDeviceConfiguration` und Auflösung über
  `automaticallyReconfiguresDisplay` (macOS 14+).
- **Entitlement:** `com.apple.security.virtualization`, lokal mit Ad-hoc-Signatur. Bridged-Netzwerk
  braucht `com.apple.vm.networking`, das Apple nur auf Antrag vergibt. Deshalb gibt es vorerst nur NAT.
- **Mindestversion:** macOS 27, nur Apple Silicon (D9).

### 5.3 Gemeinsame Basis (`shared/`)

- **VM-Konfigurationsformat:** Es ist versioniert (`format_version`). Es beschreibt die
  plattformneutrale Absicht (CPU, RAM, Disks, Firmware, Netzwerkmodus, Anzeige, Integrationen,
  Bootreihenfolge, OS-ID) und dazu je einen Plattformblock (`linux: {…}`, `macos: {…}`) für Dinge,
  die es nur auf einer Seite gibt. Ein JSON Schema und Fixtures liegen in `shared/schema/`, beide
  Plattformen testen dagegen.
- **Feature-Matrix:** `shared/FEATURES.md`, gepflegt bei jeder Änderung.

---

## 6. Zentrale Versionsnummer

Vorschlag: Die Datei `VERSION` im Root ist die einzige Quelle (Inhalt z. B. `51.0` oder
`51.alpha`).

| Ort | Wie |
|---|---|
| Meson | `version: files('../VERSION')`, das Meson ab Version 1.1 direkt liest |
| Cargo.toml / Cargo.lock | wird von `scripts/release.sh` synchronisiert (`51.0` → `51.0.0`, `51.alpha` → `51.0.0-alpha`) |
| Metainfo | `release.sh` fügt `<release version="51.0" date="…">` ein (`type="development"` für alpha/beta/rc) |
| po-Header | wird von `release.sh` synchronisiert |
| Xcode | `release.sh` setzt `MARKETING_VERSION` und erhöht `CURRENT_PROJECT_VERSION` in `project.yml` |

Ein CI-Schritt prüft, dass alle Stellen mit `VERSION` übereinstimmen.

---

## 7. Offene Entscheidungen

### E1 – Flatpak-Backend

Entschieden (D12): Variante C (Hybrid). Die Abwägung bleibt zur Nachvollziehbarkeit stehen.

**Befund**

- **GNOME Boxes** (Flathub) bringt libvirt, QEMU, spice-gtk und libosinfo selbst mit und startet
  `qemu:///session` *im Sandbox*. Das hat mehrere Nachteile:
  - QEMU ist veraltet (7.2), und es gibt kein OVMF, also weder UEFI noch Windows 11.
  - Die Rechte sind sehr breit (`--device=all`, `--filesystem=host`).
  - Es gibt kein USB, kein virtiofs und kein Bridge-Netzwerk.
  - VMs sterben mit der App.
  - Ein Patch verschiebt die QEMU-Monitor-Sockets nach `$XDG_RUNTIME_DIR`, weil die maximale Pfadlänge sonst überschritten wird.
- **virt-manager** (Flathub) bringt nur die libvirt-Client-Bibliothek mit und spricht über
  `--filesystem=/run/libvirt` mit dem Host. QEMU gibt es als optionale Extension.
- Auf Flathub gibt es keine wiederverwendbare QEMU- oder libvirt-Extension.

**Varianten**

| | A: alles mitbringen (wie Boxes) | B: nur Host-libvirt (wie virt-manager) | C: Hybrid |
|---|---|---|---|
| Einrichtung | keine | libvirt auf dem Host nötig, Gruppen | keine für session, Host für system |
| Rechte | `--device=kvm`, `dri`, `--usb=all` (Portal) | `--filesystem=/run/libvirt`, `xdg-run/libvirt`, `dri` | beides |
| Grösse | ~300–500 MB, langer CI-Build | ~30–60 MB | gross (oder per Extension aufteilbar) |
| Netzwerk | nur User-Mode (passt/slirp) | alles, inkl. Bridge | session: User-Mode, system: alles |
| virtiofs, TPM, UEFI | selbst mitbringen (virtiofsd, swtpm, edk2) | vom Host | session: mitbringen, system: Host |
| Sicherheitsupdates QEMU | unsere Pflicht | Distribution | beides |
| Immutable Distros (Silverblue) | funktioniert | braucht Layering | funktioniert |
| VMs nach App-Ende | stoppen (oder Hintergrundmodus) | laufen weiter | je nach Verbindung |

**Empfehlung: C.** Die App bringt aktuelles libvirt, QEMU, edk2, swtpm und passt selbst mit und
läuft ohne Einrichtung auf `qemu:///session` im Sandbox, so wie Boxes, aber aktuell und mit UEFI,
Secure Boot und TPM. Zusätzlich erhält sie `--filesystem=/run/libvirt`, um optional mit dem
`qemu:///system` des Hosts zu sprechen, für Bridge-Netzwerk und VMs, die weiterlaufen sollen.
Die Rechte bleiben eng (`kvm`, `dri`, USB nur über das Portal, kein `host`, kein `device=all`), und der Systemcheck erklärt beide Wege.
Den mitgebrachten QEMU-Teil später in eine eigene Extension auszulagern, ist möglich, aber für 51.0
nicht nötig.

Offene Prüfpunkte zu C:
- virtiofs in der Session im Sandbox (unprivilegierter virtiofsd)
- USB-Weiterleitung über SPICE usbredir, Geräte über das USB-Portal (`--usb=all`)
- Pfade zu Disk-Images, die der Host-Daemon im system-Modus lesen kann (Sandbox-Pfade sind dort unsichtbar)

### E2 – Gemeinsamer Rust-Kern über UniFFI

Entschieden (D13): Rust-Kern. Er erzeugt zusätzlich das libvirt-XML aus dem gemeinsamen Format (D10).

Cargo zeigt, dass das funktioniert (`core/` + `ffi/` + XcodeGen-Pre-Build-Skript).

**Was in einen Kern `hostel-core` gehören würde**
- Das VM-Konfigurationsformat: Laden, Speichern, Migration zwischen Formatversionen, Validierung
- Standardwerte pro Betriebssystem
- Die OS-Erkennung aus ISOs: Volume-ID, Systemkennung und Herausgeber werden mit den Regeln aus
  der osinfo-db verglichen. Die osinfo-db ist reines XML, dafür braucht es kein libosinfo. Das
  wäre der grösste Gewinn, denn auf macOS gibt es libosinfo sonst nicht.
- Das Ergebnismodell des Systemchecks (ID, Status, Lösungsvorschlag als Code). Die Texte bleiben in
  den Frontends (gettext bzw. xcstrings), damit der Kern frei von Übersetzungen bleibt.

**Vorteile**
- Format, Migrationen und Validierung gibt es nur einmal. Auseinanderlaufende Implementierungen
  sind bei einem versionierten Format der häufigste Fehler.
- OS-Erkennung und Standardwerte sind auf beiden Plattformen identisch.
- Die Pipeline ist aus Cargo bekannt (Skripte, CI und die Prüfung „frei von GTK“ lassen sich übernehmen).

**Nachteile**
- Der macOS-Build braucht eine Rust-Toolchain, und der Xcode-Build wird langsamer.
- Die Grenze zwischen Swift und Rust kostet Aufwand (UniFFI-Typen, Fehler, Async).
- Ein Swift-Entwickler allein kann die Mac-App nicht vollständig pflegen.
- Die wirklich plattformspezifische Logik (Systemcheck-Prüfungen, Backends) bleibt ohnehin getrennt.

**Alternative:** kein gemeinsamer Code, nur JSON Schema und Fixtures in `shared/schema/`. Beide
Seiten implementieren selbst und werden gegen dieselben Fixtures getestet. Die OS-Erkennung auf
macOS wäre dann eine eigene Swift-Implementierung.

**Empfehlung:** Rust-Kern, schlank gehalten (Format, Validierung, Standardwerte, OS-Erkennung),
gleich aufgebaut wie Cargo. Ohne Rücksprache wird nichts davon gebaut.

### E3 – Konfigurationsformat

Entschieden (D10): ein JSON-Format als einzige Quelle auf beiden Plattformen, daraus wird die
native Konfiguration erzeugt. JSON, weil Swift es mit `Codable` ohne Zusatzbibliothek liest und
JSON Schema für die Validierung etabliert ist.

### E4 – Anzeigetechnik

Entschieden (D11): ein eigenes GTK4-Widget in Hostel (`linux/src/display/`) auf Basis von
`spice-client-glib`. In Phase 3 auf echter Hardware bestätigt (`shared/docs/display.md`).

| Aufgabe | Umsetzung |
|---|---|
| Bild | `gdk::MemoryTexture`, später `gdk::DmabufTexture` (ohne Kopie) |
| Tastatur | Hardware-Keycodes → PC-Scancodes (vom Tastaturlayout unabhängig), `inhibit_system_shortcuts` |
| Maus | absolut (USB-Tablet/SPICE-Agent); relativer Modus unter Wayland nicht möglich (GTK4 kann den Zeiger nicht einfangen) |
| Mauszeiger, Auflösung, Zwischenablage | Signale von `spice-client-glib` → GTK |
| USB-Weiterleitung | USB-Gerätemanager von `spice-client-glib`, eigene Auswahl-UI |

Der Code von rdw dient nur als Referenz. Code wird nur übernommen, wenn seine Lizenz zu MPL-2.0 passt.

### E5 – OS-Erkennung auf Linux

Entschieden mit D13: Der Kern wertet die osinfo-db (XML) direkt aus, auf beiden Plattformen. libosinfo und das Crate `libosinfo` werden nicht verwendet. Die osinfo-db wird als Quelle im Flatpak-Manifest bzw. als Ressource der Mac-App mitgeliefert.

### E6 – Minimale macOS-Version

Entschieden: macOS 27, nur Apple Silicon (siehe D9).

---

## 8. Risiken

| # | Risiko | Massnahme |
|---|---|---|
| R1 | Es gibt kein GTK4-Widget für SPICE oder VNC upstream. | Eigenes Widget (D11), Prototyp in Phase 3 vor jeder VM-Verwaltung. Relativer Mausmodus unter Wayland bleibt eine Lücke (nur alte Gäste ohne Tablet/Agent). |
| R2 | QEMU und libvirt im Flatpak sind gross, brauchen lange CI-Builds und regelmässige Sicherheitsupdates. | Module aus den Flathub-Manifesten von virt-manager übernehmen und aktuell halten. CI-Cache für flatpak-builder. |
| R3 | Die Multipass-VM auf dem Mac hat kein KVM. | Echte VM-Tests auf dem separaten Linux-Rechner (D6). |
| R4 | Unterschiede im Funktionsumfang zwischen den Plattformen (TPM, Secure Boot, BIOS, Bootreihenfolge, USB-Weiterleitung fehlen in Virtualization.framework). | Feature-Matrix ehrlich führen, nicht verfügbare Optionen in der UI ausblenden und begründen. |
| R5 | Die Pfadlänge von UNIX-Sockets im Sandbox (108 Bytes) | Den libvirt-Patch aus Boxes/virt-manager übernehmen. |

---

## 9. Phasen

1. **Analyse und Plan** (dieses Dokument und `shared/FEATURES.md`). *Abgeschlossen: alle Entscheidungen getroffen (D1–D13).*
2. **Linux-Grundgerüst:**
   - libadwaita-App mit Systemcheck-Seite, Übersetzung (de), About-Dialog, Icons und Metainfo
   - Flatpak-Manifest (je nach E1 zunächst ohne QEMU-Module), Skripte `vm-*.sh` und `release.sh`
   - CI-Workflow inklusive Veröffentlichung auf `flatpak.rueegger.dev`
   - LICENSE (MPL-2.0), README und CLAUDE.md
3. **Anzeige-Prototyp (abgeschlossen, siehe `shared/docs/display.md`):** Minimales eigenes Widget (Bild, Tastatur, absolute Maus,
   Auflösungsanpassung) gegen eine laufende VM auf dem KVM-Rechner. Vergleich mit rdw4-spice.
   Samuel testet Eingabeverzögerung, Schweizer Tastatur, HiDPI und Zwischenablage.
   Ergebnis in `shared/docs/display.md`.
4. **Linux-VM-Verwaltung:**
   - Assistent (ISO, OS-Erkennung, Standardwerte) und erweiterte Einstellungen
   - Starten, Stoppen, Pausieren, Snapshots
   - Eingebettete Anzeige
5. **macOS-Grundgerüst:** SwiftUI-App mit Systemcheck und VM-Erstellung über Virtualization.framework,
   mit dem Rust-Kern über UniFFI.
6. **Funktionen auf Knopfdruck:**
   - Zwischenablage, geteilte Ordner, Auflösungsanpassung, USB-Weiterleitung (Linux)
   - Anleitungen für Gast-Komponenten (spice-vdagent, virtiofs-Mount)

Nach jeder Phase folgt eine Vorstellung und Abnahme, bevor es weitergeht.
