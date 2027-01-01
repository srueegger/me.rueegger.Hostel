# VM-Konfigurationsformat (Version 1)

Stand: 2026-12-17 — Version 1, abgestimmt (Entscheidungen D10, D14–D17 in `docs/PLAN.md`).

Eine `config.json` pro virtueller Maschine ist auf Linux und macOS die
einzige Quelle (D10). Hostel erzeugt daraus die native Konfiguration:
libvirt-Domain-XML auf Linux, `VZVirtualMachineConfiguration` auf macOS.
Der gemeinsame Rust-Kern `hostel-core` liest, prüft, migriert und schreibt
das Format (D13).

## Beispiel

```json
{
  "format": "hostel-vm",
  "format_version": 1,
  "id": "6f1c2b0e-8d6a-4c2e-9a51-3b7e2f0c9d41",
  "name": "Fedora 45",
  "created": "2026-12-17T20:15:00Z",
  "architecture": "x86_64",
  "os": {
    "id": "http://fedoraproject.org/fedora/45",
    "name": "Fedora Linux 45",
    "family": "linux"
  },
  "cpu": { "cores": 4 },
  "memory": { "mib": 4096 },
  "firmware": { "type": "uefi", "secure_boot": true },
  "tpm": { "enabled": false },
  "disks": [
    {
      "id": "system",
      "file": "disks/system.qcow2",
      "format": "qcow2",
      "size_bytes": 68719476736
    }
  ],
  "media": [
    { "id": "installer", "file": "/home/samuel/Downloads/Fedora-Workstation-Live-45.iso" }
  ],
  "boot_order": ["media:installer", "disk:system"],
  "network": { "mode": "nat", "mac": "52:54:00:3a:9f:12" },
  "display": { "resolution": "auto" },
  "integrations": {
    "clipboard": true,
    "microphone": false,
    "offer_tools": true,
    "auto_resize": true,
    "shared_folders": [],
    "usb_redirection": false
  },
  "linux": { "connection": "session", "machine": "q35" },
  "macos": {}
}
```

## Regeln

- **Pfade** in `disks` sind relativ zum VM-Ordner, damit ein VM-Ordner
  verschoben oder kopiert werden kann. Installationsmedien (`media`) dürfen
  absolut sein.
- **Einheiten** stehen im Feldnamen (`mib`, `size_bytes`); keine Texte wie
  `"4 GB"`.
- **Plattformblöcke** (`linux`, `macos`) enthalten nur, was es auf einer
  Seite gibt. Was eine Plattform nicht kann (z. B. TPM auf macOS), bleibt im
  gemeinsamen Teil stehen und wird dort ignoriert; die Feature-Matrix
  dokumentiert das.
- **Vorwärtskompatibel:** Unbekannte Felder werden beim Lesen behalten und
  beim Schreiben wieder ausgegeben. Eine ältere Hostel-Version zerstört so
  nichts, was eine neuere geschrieben hat.
- **Versionen:** `format_version` zählt bei inkompatiblen Änderungen hoch;
  der Kern migriert ältere Versionen beim Lesen. Eine VM mit höherer
  Version als bekannt öffnet Hostel nicht und erklärt, dass sie mit einer
  neueren Hostel-Version erstellt wurde; so kann nichts beschädigt werden.
- **Validierung** im Kern, mit Fehlern als Codes (die Frontends übersetzen):
  z. B. `cores` ≥ 1, `memory` ≥ 256 MiB, eindeutige `id`s, `boot_order`
  verweist nur auf vorhandene Einträge, Secure Boot nur mit UEFI.
- **Startreihenfolge:** Der Assistent trägt den Datenträger vor dem
  Installationsabbild ein. Die Firmware überspringt einen leeren Datenträger;
  nach der Installation startet so direkt das installierte System.
- Ein **JSON Schema** (`shared/schema/hostel-vm-1.schema.json`) und
  **Beispieldateien** (`shared/schema/examples/`) liegen im Repo; beide
  Plattformen testen gegen dieselben Beispiele.

## VM-Paket (D14, D18)

Jede VM ist ein Paket-Ordner mit der Endung `.hostel`. Auf macOS ist er als
Dokumentpaket registriert und erscheint im Finder als eine Datei; unter
Linux ist es ein Ordner mit Endung. Die VM läuft direkt darin; kopiert man
das Paket, kopiert man die ganze VM.

```
Fedora 45.hostel/
├── config.json
├── disks/system.qcow2
├── nvram.fd            (UEFI-Variablen)
├── tpm/                (swtpm-Zustand, z. B. Schlüssel von BitLocker)
└── snapshots/<id>/     (D17, siehe «Snapshots»)
    ├── snapshot.json
    ├── memory.save     (Arbeitsspeicher, nur bei laufender VM)
    ├── nvram.fd
    └── tpm/
```

Standard ist `<Hostel-Datenordner>/machines/<Name>.hostel/` (der Name beim
Anlegen; ein späteres Umbenennen ändert nur `name` in der Konfiguration):

- Linux (Flatpak): `~/.var/app/me.rueegger.Hostel/data/hostel/machines/`
- macOS: `~/Library/Application Support/Hostel/machines/`

Im Assistenten lässt sich ein anderer Ordner wählen (z. B. eine externe
SSD). Im Flatpak geschieht das über den Dateiauswahl-Dialog, der den Ordner
dauerhaft für Hostel freigibt.

## Geteilter Ordner

`integrations.shared_folders` ist eine Liste; Hostel verwendet den ersten
Eintrag:

```json
{ "tag": "hostel", "path": "/home/me/Austausch", "enabled": true, "read_only": false }
```

- `tag` ist der Name, unter dem der Gast den Ordner einbindet.
- `enabled: false` merkt sich den Ordner, teilt ihn aber nicht.
- Fehlt der Ordner beim Start (z. B. USB-Stick), startet die VM ohne ihn.
- Der Inhalt gehört weder zu Snapshots noch zum Export.

## Snapshots

Ein Snapshot friert die bisherigen Disk-Dateien ein; die VM schreibt danach
in neue qcow2-Dateien, die darauf aufbauen (`disks/system-<Kürzel>.qcow2`,
Verweis nur über den Dateinamen, damit das Paket verschiebbar bleibt).

- `snapshot.json` (`hostel-snapshot`, Version 1) enthält Name, Zeitpunkt,
  ob der Arbeitsspeicher dabei ist, und die ganze Konfiguration von damals.
- `snapshot` in `config.json` (und in der Konfiguration eines Snapshots)
  nennt den Snapshot, auf dem der Zustand aufbaut. So entsteht ein Baum.
- **Zurücksetzen** legt neue Disk-Dateien auf den eingefrorenen an, holt
  `nvram.fd`, `tpm/` und die Einstellungen zurück (der Name der VM bleibt)
  und lädt den Arbeitsspeicher, falls vorhanden.
- **Löschen** führt die eingefrorene Datei mit ihrem Nachfolger zusammen.
  Bauen noch mehrere Zustände darauf auf oder läuft die VM, bleibt der
  Snapshot verborgen (`"deleted": true`), bis das geht: nach der nächsten
  Änderung oder vor dem nächsten Start. Derselbe Vermerk deckt einen
  Absturz während der Aufnahme ab.
- Regeln und Reihenfolge: `hostel_core::snapshots` und
  `linux/src/machines/snapshots.rs`.

## Bibliothek

`<Hostel-Datenordner>/library.json` hält fest, welche VMs Hostel kennt und
wo ihre Ordner liegen. Sie enthält nur Verweise, keine Einstellungen:

```json
{
  "format": "hostel-library",
  "format_version": 1,
  "machines": [
    { "id": "6f1c2b0e-8d6a-4c2e-9a51-3b7e2f0c9d41", "path": "machines/Fedora 45.hostel" },
    { "id": "0b9e4a77-2f3c-4d18-8f6e-5c1d2a3b4e5f", "path": "/run/media/samuel/SSD/VMs/Windows 11.hostel" }
  ]
}
```

Relative Pfade gelten ab dem Datenordner. Fehlt ein Ordner (z. B. SSD nicht
angeschlossen), zeigt Hostel die VM als «nicht verfügbar» statt sie zu
entfernen.

## Export-Datei (D18)

`Name.hostel-export` ist eine einzelne Datei zum Weitergeben und
Archivieren: ein komprimiertes Archiv (tar mit zstd) mit dem Inhalt des
Pakets. Disks stehen darin als qcow2, also nur mit belegten Blöcken.
Reihenfolge im Archiv: `export.json`, `config.json`, dann der Rest. So lässt
sich der Inhalt anzeigen, ohne alles zu entpacken.

```json
{
  "format": "hostel-export",
  "format_version": 1,
  "content_bytes": 9126805504,
  "disk_bytes": 9122611200,
  "snapshots": 2
}
```

`content_bytes` ist die Summe aller Dateigrössen (mehr wird nicht entpackt),
`disk_bytes` der belegte Platz.

**Nicht dabei** sind Installationsmedien, Pfade dieses Computers und der
Arbeitsspeicher von Snapshots: Er enthält eine Maschinenbeschreibung, der
libvirt und QEMU vertrauen. Auf Wunsch fehlen auch die Snapshots; dann wird
jede Disk mit ihren Grundlagen zu einer Datei zusammengefasst.

**Beim Import** vertraut Hostel der Datei nicht (`hostel_core::transfer`):

- nur bekannte Dateien an bekannten Orten, keine Links, keine doppelten Namen;
- Disks dürfen nur auf qcow2-Dateien im selben Ordner aufbauen und keine
  externen Datendateien nennen; Kennungen dürfen keine Pfade sein;
- Netzwerkbrücke, Systemdienst und Mikrofon werden ausgeschaltet, auch in den
  Einstellungen der Snapshots;
- gibt es die Maschine (`id`) hier schon, erhält die Kopie eine neue Kennung
  und Netzwerkadresse;
- das Paket entsteht erst, wenn alles geprüft ist.

«Importieren» entpackt sie wieder zu einem Paket `Name.hostel`; auf macOS
wird dabei qcow2 in Raw umgewandelt (D16).

Vor dem Import prüft Hostel die Architektur (`architecture` in
`config.json`): Virtualization.framework auf Apple Silicon führt nur ARM-Gäste
aus, eine x86_64-VM wird dort mit einer klaren Erklärung abgelehnt.

## Verhalten

- Laufende VMs laufen weiter, wenn Hostel geschlossen wird (D15).
- Linux legt Disks als qcow2 an (D16); Snapshots sind extern und enthalten
  den Arbeitsspeicher (D17).
