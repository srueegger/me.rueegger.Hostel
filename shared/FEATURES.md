# Hostel – Feature-Matrix

Welche Option auf welcher Plattform wie umgesetzt wird. Diese Datei wird bei jeder
Änderung an Funktionen mitgepflegt.

Stand: 2027-01-01 (51.alpha: Systemcheck, Anzeige und VM-Verwaltung unter Linux umgesetzt; ⚑ = auf echter Hardware noch nicht geprüft)

Legende: 🟢 umgesetzt · ✅ geplant und umsetzbar · ⚠️ mit Einschränkung · ❌ technisch nicht verfügbar · ❓ noch zu prüfen

## Systemcheck

| Check | Linux | macOS |
|---|---|---|
| CPU-Virtualisierung | 🟢 `vmx`/`svm` in `/proc/cpuinfo` | ✅ `VZVirtualMachineConfiguration.isSupported` |
| `/dev/kvm` vorhanden und beschreibbar | 🟢 | – |
| Gruppen `kvm`, `libvirt` | 🟢 über die Zugriffsprüfung von `/dev/kvm` bzw. die libvirt-Verbindung | – |
| libvirt-Dienst und Verbindung | 🟢 session (lesend/schreibend), system (nur lesend, damit polkit nie nach einem Passwort fragt) | – |
| VirtualBox-Kernelmodule | 🟢 `/proc/modules` | – |
| IOMMU (Passthrough) | 🟢 optional, `/sys/class/iommu` | – |
| Verschachtelte Virtualisierung | 🟢 optional, `kvm_*/parameters/nested` | – |
| Flatpak-Rechte | 🟢 `/.flatpak-info` | – |
| Architektur und OS-Version | – | ✅ Apple Silicon und macOS 27 (Mindestanforderung) |
| Virtualization-Entitlement | – | ✅ |
| Freier Speicherplatz | 🟢 | ✅ |

## VM-Verwaltung

| Funktion | Linux (libvirt/QEMU) | macOS (Virtualization.framework) |
|---|---|---|
| Assistent mit ISO-Auswahl | 🟢 | ✅ |
| OS-Erkennung | 🟢 osinfo-db über `hostel-core`, dazu eigene Einträge (Linux Mint, neuere Ubuntu) und allgemeines Linux | ✅ osinfo-db über `hostel-core` (UniFFI) |
| CPU-Kerne, RAM | 🟢 | ✅ |
| Diskgrösse | 🟢 (nur vergrössern) | ✅ |
| Diskformat | 🟢 qcow2 (D16) | ⚠️ nur Raw (sparse); ASIF ❓ |
| Firmware UEFI | 🟢 eigener edk2-Build mit Hostel-Logo (x86_64), edk2 aus QEMU (ARM) | ✅ `VZEFIBootLoader` |
| Firmware BIOS | 🟢 SeaBIOS | ❌ |
| Secure Boot | 🟢 ⚑ (Windows-11-Setup startet, Installation noch offen) eigener edk2-Build, Microsoft-Schlüssel aus Fedoras Paket; Build prüft die Firmware (`--verify-firmware`) | ❌ |
| TPM | 🟢 ⚑ swtpm, Zustand im VM-Paket | ❌ |
| Netzwerk NAT/User-Mode | 🟢 | ✅ `VZNATNetworkDeviceAttachment` |
| Netzwerk Bridge | 🟢 ⚑ nur über `qemu:///system` des Hosts | ⚠️ braucht Entitlement `com.apple.vm.networking` (Apple-Antrag) |
| Anzeige und Auflösung | ✅ | ✅ |
| Ton | 🟢 Wiedergabe über SPICE (x86_64); Mikrofon pro VM einschaltbar (Standard: aus) | ✅ `VZVirtioSoundDeviceConfiguration` |
| Bootreihenfolge | 🟢 Datenträger zuerst (leer: Installationsabbild) / Installationsabbild zuerst | ❌ nicht konfigurierbar |
| Starten, Stoppen, Pausieren | 🟢 | ✅ |
| Snapshots | 🟢 extern (qcow2), bei laufender VM mit Arbeitsspeicher; nur mit Hostels eigenem libvirt-Dienst | ⚠️ Maschinenzustand (macOS 14+) und eigene Disk-Kopien per APFS-Clone |
| Export und Import als eine Datei | 🟢 `.hostel-export` (tar mit zstd), auf Wunsch mit Snapshots ohne Arbeitsspeicher; fremde Dateien werden geprüft | ✅ dasselbe Format, Disks werden in Raw umgewandelt; nur ARM-Gäste |
| Eingebettete Anzeige | 🟢 eigenes GTK4-Widget auf `spice-client-glib` ([shared/docs/display.md](docs/display.md)) | ✅ `VZVirtualMachineView` |

## Gast einrichten (Funktionen auf Knopfdruck)

| Integration | Linux | macOS | Im Gast nötig |
|---|---|---|---|
| Gemeinsame Zwischenablage | 🟢 SPICE-Agent: Text und Bilder in beide Richtungen, nur solange die VM den Fokus hat; pro VM abschaltbar | ✅ `VZSpiceAgentPortAttachment` (macOS 13+, Linux-Gäste) | `spice-vdagent` |
| Gast-Tools anbieten | 🟢 Popup, wenn ein installiertes System ohne SPICE-Agent läuft, und Menüeintrag; Windows (x86_64): CD aus dem Flatpak, Linux: Befehl der Distribution; pro VM abschaltbar | ❓ | – |
| Geteilter Ordner | 🟢 virtiofs, im laufenden Betrieb schaltbar, auf Wunsch nur lesen; mit Landlock auf den Ordner beschränkt; nicht mit dem Systemdienst | ✅ `VZVirtioFileSystemDeviceConfiguration` | Linux: einmaliger Befehl; Windows: WinFsp und virtio-win (Gast-Tools-CD) |
| Auflösung automatisch anpassen | 🟢 SPICE-Agent, in Gerätepixeln (fraktionale Skalierung); pro VM abschaltbar | ✅ `automaticallyReconfiguresDisplay` (macOS 14+) | `spice-vdagent` (Linux-Gäste) |
| USB-Weiterleitung | ✅ SPICE usbredir, Gerät über das USB-Portal (`--usb=all`, Flatpak 1.16); braucht einmalig eine Systemregel | ❌ | – |
