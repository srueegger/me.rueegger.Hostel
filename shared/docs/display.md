# Anzeige der virtuellen Maschine (Phase 3)

Stand: 2026-12-17

## Ergebnis

**Das eigene GTK4-Widget (D11) trägt.** Auf dem KVM-Testrechner (Minix,
i5-12600H, GNOME 51 unter Wayland, 125 % fraktionale Skalierung) zeigt
Hostel eine Fedora Workstation 45 Live in einer KVM-VM innerhalb der
Flatpak-Sandbox an. Samuel hat geprüft:

- Bild erscheint, mit erhaltenem Seitenverhältnis
- Die Auflösung des Gasts folgt der Fenstergrösse (über spice-vdagent)
- Die Skalierung stimmt nach der Korrektur für fraktionale Skalierung (siehe unten)
- Tastatur, Maus und Mausrad funktionieren; das Mausrad nach der Korrektur
  für «natürliches Scrollen»

Gemessen im Leerlauf (Gast auf dem Desktop): 0 % CPU, rund 130 MB Speicher
für den Hostel-Prozess.

**Empfehlung:** Das eigene Widget ist der Weg für Hostel. Phase 4 baut die
VM-Verwaltung darauf auf.

## Aufbau

```
Hostel (GTK 4)                         Flatpak-Sandbox
┌─────────────────────────┐            ┌────────────────────────────┐
│ HostelDisplay           │  SPICE     │ virtqemud (libvirt 12.10)  │
│  linux/src/display/     │◄──────────►│ qemu-system-x86_64 11.0.1  │
│  spice-client-glib 0.43 │  UNIX-     │  --spice unix=…            │
└─────────────────────────┘  Socket    └────────────────────────────┘
```

- **Protokoll:** `spice-client-glib` aus spice-gtk 0.43, gebaut mit
  `-Dgtk=disabled`: ohne das GTK3-Widget und ohne GTK3. Die Rust-Bindings
  sind das Crate `spice-client-glib` 0.8.
- **Verbindung:** SPICE lauscht auf einem UNIX-Socket in
  `$XDG_RUNTIME_DIR/hostel/`. Der Pfad bleibt kurz genug (unter 108 Bytes),
  und es ist kein Netzwerk-Port offen.
- **Bild:** Bei `display-primary-create` und `display-invalidate` wird das
  Primär-Surface als `gdk::MemoryTexture` (`B8g8r8x8`) übernommen und mit
  `append_scaled_texture` gezeichnet.
- **Tastatur:** Hostel sendet die physische Taste. Der Hardware-Keycode von
  GDK wird in einen PC-Scancode (Set 1, erweiterte Tasten als 0x100 + Code)
  übersetzt; das Layout wendet der Gast an. AltGr, die Taste `<` auf
  ISO-Tastaturen und Super sind abgedeckt (`display/keymap.rs`, mit Tests).
  Systemkürzel werden über `gdk::Toplevel::inhibit_system_shortcuts` an den
  Gast weitergegeben, solange er den Fokus hat. Beim Verlassen des Fokus
  werden gedrückte Tasten im Gast losgelassen.
- **Maus:** Im Client-Modus (USB-Tablet oder Agent) werden absolute
  Positionen gesendet. Das Mausrad schickt die physische Richtung, die
  Einstellung «natürliches Scrollen» des Gasts entscheidet.
- **Auflösung:** 300 ms nach der letzten Grössenänderung fordert Hostel die
  Fenstergrösse in **Gerätepixeln** an (`gdk::Surface::scale()`, fraktional).
- **Zwischenablage** (`display/clipboard.rs`): Text und Bilder (an den Gast
  als PNG). Beide Seiten kündigen nur an, was sie haben; die Daten fliessen
  erst beim Einfügen. Der Gast nimmt nur teil, solange die Anzeige den Fokus
  hat: Eine VM im Hintergrund sieht weder, was auf dem Desktop kopiert wird,
  noch kann sie es ersetzen. Zeilenenden werden für Windows-Gäste
  umgewandelt. Die Maus-Auswahl (PRIMARY) wird nicht geteilt. Ausgeschaltet
  sperrt auch der SPICE-Server (`<clipboard copypaste='no'/>`).
- **Ton:** `spice::Audio` spielt den Ton des Gasts über GStreamer ab,
  solange die Anzeige verbunden ist. Ohne `integrations.microphone`
  hat das Soundgerät nur einen Ausgang (`<codec type='output'/>`), der Gast
  bekommt also kein Mikrofon.
- **Mauszeiger:** Die Form kommt aus dem Cursor-Kanal und wird zum
  `gdk::Cursor` des Widgets.

## Korrekturen aus dem Test auf echter Hardware

| Befund | Ursache | Lösung |
|---|---|---|
| Bild zu klein und unscharf bei 125 % | `Widget::scale_factor()` ist ganzzahlig (2 statt 1,25): Hostel forderte die doppelte Auflösung an und verkleinerte sie dann | `gdk::Surface::scale()` (fraktional); Test für 1200 × 800 bei 1,25 → 1500 × 1000 |
| Mausrad «natürlich», obwohl der Gast das nicht will | GDK liefert die Richtung schon umgekehrt, wenn der Desktop «natürliches Scrollen» nutzt | `ScrollEvent::relative_direction()` auswerten und die physische Richtung senden |
| Prototyp öffnete sich nicht neu, solange eine alte Instanz lief | Einzelinstanz-Anwendung: der Start wurde an die alte Instanz weitergereicht, die ISO ging verloren | `--prototype-vm` läuft als eigene Instanz (`NON_UNIQUE`) |

## Vergleich mit rdw4-spice

rdw (Marc-André Lureau, MIT-Lizenz) wurde als Referenz im Quelltext
gelesen, aber nicht gebaut: Es ist nicht auf crates.io, hat keine Tags und
braucht für das Bauen cbindgen-Module und gepatchte Git-Abhängigkeiten
(`epoxy`). Für Hostel wäre es eine zusätzliche, schwer zu pinnende
Abhängigkeit im Flatpak. Funktional deckt das eigene Widget den Umfang ab,
den Hostel braucht; rdw bietet darüber hinaus:

- GL-Scanout und dmabuf (ohne Kopie des Bildes): sinnvoll für 3D-Beschleunigung
  (virgl), für Hostel ab Phase 6 oder später
- Mehrere Monitore pro Kanal

Diese Teile können bei Bedarf als Vorlage dienen; die Lizenz (MIT) passt zu
MPL-2.0.

## Bekannte Lücken

| Lücke | Bedeutung | Plan |
|---|---|---|
| Windows: Auflösung folgt dem Fenster nicht | Windows läuft mit der VGA-Karte, die der Agent nicht umstellen kann. Nötig wäre eine andere Grafikkarte, sobald die Gast-Tools (mit Treiber) installiert sind. |
| Relativer Mausmodus ohne Zeiger-Fang | GTK 4 bietet unter Wayland keine API zum Einfangen des Zeigers. Betrifft nur Gäste ohne USB-Tablet und ohne Agent (z. B. sehr alte Systeme). Hostel legt immer ein USB-Tablet an. | dokumentiert, keine Lösung in GTK 4 |
| Ganzes Bild wird bei jeder Änderung kopiert | Im Leerlauf ohne Belang (0 % CPU), bei Videos im Gast spürbar | später: `gdk::MemoryTextureBuilder` mit `update-region`, oder dmabuf über GL-Scanout |
| USB-Weiterleitung | Verbunden (`linux/src/usb/`): Das Portal öffnet das Gerät, `spice-client-glib` erhält die offene Datei. Endet die Verbindung, gehört das Gerät wieder dem Computer. | erledigt |
| Dateien in der Zwischenablage | nur Text und Bilder | geteilte Ordner |
| Nur ein Monitor | | später |

## Nebenbefunde

- Der libvirt-Dienst (`virtqemud`) aus der Sandbox läuft nach dem Schliessen
  der App weiter und bedient die nächste Instanz. VMs überleben damit das
  Schliessen des Fensters, solange die Sitzung besteht. Phase 4 soll das
  bewusst nutzen und im UI zeigen.
- Im Flatpak ist `/sys/module` verborgen: Der Systemcheck kann die
  verschachtelte Virtualisierung dort nicht prüfen und meldet «Unbekannt».
- libvirt meldet Fehler übersetzt. Der Systemcheck erkennt einen fehlenden
  Dienst deshalb am fehlenden Socket, nicht am Fehlertext.

## Ausprobieren

```bash
scripts/flatpak.sh   # bauen und installieren (Branch «devel»)
flatpak run --branch=devel --filesystem=xdg-download:ro me.rueegger.Hostel --prototype-vm ~/Downloads/<iso>
```

Auf dem zweiten Testrechner: `scripts/kvm-flatpak.sh` und
`scripts/kvm-prototype.sh <iso>`.
