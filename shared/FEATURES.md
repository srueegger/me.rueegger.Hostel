# Hostel – Feature-Matrix

Welche Option auf welcher Plattform wie umgesetzt wird. Diese Datei wird bei jeder
Änderung an Funktionen mitgepflegt.

Stand: 2026-12-17 (51.alpha: Systemcheck und Anzeige-Prototyp unter Linux umgesetzt, alles andere geplant)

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
| Assistent mit ISO-Auswahl | ✅ | ✅ |
| OS-Erkennung | ✅ osinfo-db über `hostel-core` | ✅ osinfo-db über `hostel-core` (UniFFI) |
| CPU-Kerne, RAM | ✅ | ✅ |
| Diskgrösse | ✅ | ✅ |
| Diskformat | ✅ qcow2, raw | ⚠️ nur Raw (sparse); ASIF ❓ |
| Firmware UEFI | ✅ OVMF/edk2 | ✅ `VZEFIBootLoader` |
| Firmware BIOS | ✅ SeaBIOS | ❌ |
| Secure Boot | ✅ OVMF mit Secure Boot | ❌ |
| TPM | ✅ swtpm | ❌ |
| Netzwerk NAT/User-Mode | ✅ | ✅ `VZNATNetworkDeviceAttachment` |
| Netzwerk Bridge | ⚠️ nur über `qemu:///system` des Hosts | ⚠️ braucht Entitlement `com.apple.vm.networking` (Apple-Antrag) |
| Anzeige und Auflösung | ✅ | ✅ |
| Bootreihenfolge | ✅ | ❌ nicht konfigurierbar |
| Starten, Stoppen, Pausieren | ✅ | ✅ |
| Snapshots | ✅ libvirt-Snapshots (qcow2) | ⚠️ Maschinenzustand (macOS 14+) und eigene Disk-Kopien per APFS-Clone |
| Eingebettete Anzeige | 🟢 Prototyp: eigenes GTK4-Widget auf `spice-client-glib` ([shared/docs/display.md](docs/display.md)); in die VM-Verwaltung eingebunden ab Phase 4 | ✅ `VZVirtualMachineView` |

## Gast einrichten (Funktionen auf Knopfdruck)

| Integration | Linux | macOS | Im Gast nötig |
|---|---|---|---|
| Gemeinsame Zwischenablage | ✅ SPICE-Agent-Kanal | ✅ `VZSpiceAgentPortAttachment` (macOS 13+, Linux-Gäste) | `spice-vdagent` |
| Geteilte Ordner | ⚠️ virtiofs (im Flatpak-Session-Modus ❓) | ✅ `VZVirtioFileSystemDeviceConfiguration` | Mount-Befehl bzw. Treiber |
| Auflösung automatisch anpassen | 🟢 im Prototyp: SPICE-Agent, in Gerätepixeln (fraktionale Skalierung) | ✅ `automaticallyReconfiguresDisplay` (macOS 14+) | `spice-vdagent` (Linux-Gäste) |
| USB-Weiterleitung | ⚠️ SPICE usbredir, braucht `--device=usb` | ❌ | – |
