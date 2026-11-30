# Windows-Updates im Benutzerprofil

Der Button „Jetzt aktualisieren“ startet für NSIS-, MSI- und portable Installationen denselben Ablauf: signiertes Paket herunterladen, lokale Sicherung erstellen, still im Benutzerprofil installieren und die neue Version starten. Eine AD-Mitgliedschaft oder eine HKCU-Installationsregistrierung ist nicht erforderlich. Die frühere Meldung „Updates durch die EDV“ entfällt.

## Installationsweg

- Der Updater fordert ausdrücklich `windows-x86_64-nsis` an, auch aus einer MSI-Version.
- Tauri prüft die Paketsignatur vor dem Schreiben/Ausführen. Der native Befehl akzeptiert nur die von Tauri erzeugte Ressource, keine URL oder Installerargumente vom Frontend.
- Ab Version **0.1.48** enthält der NSIS-Installer die benutzerspezifische Vorlage. Ältere Pakete werden vom neuen Installationsbefehl abgewiesen, weil deren MSI-Erkennung eine administrative Deinstallation auslösen könnte.
- Ziel ist ausschließlich `LocalAppData\DMH Backup` (beim Admin-Test dessen eigener Produktordner). Alte InstallLocation-Werte und `/D`-Argumente dürfen den Zielpfad nicht nach Program Files umlenken.
- MSI/HKLM-Installationen bleiben unangetastet. Es gibt keine Reparatur, Deinstallation, UAC-Abschaltung oder Änderung von Unternehmensrichtlinien.
- Startmenü- und Desktopverknüpfungen des aktuellen Benutzers zeigen nach der Installation auf die neue Kopie. Gepinnte alte MSI-Verknüpfungen werden durch den neuen App-Launcher auf eine neuere Benutzerkopie weitergeleitet. Entwicklungsbuilds werden nicht weitergeleitet.
- Datenbank, Konten und Einstellungen behalten dieselbe App-ID und denselben AppData-Speicher. Vor dem Übergang wird die vorhandene Abschlusssicherung ausgeführt.

## Übergabe und Fehler

Der native Befehl sperrt parallele Installationen und kontrolliert das Benutzerverzeichnis vor und nach dem Download. Signatur-, Schreib- und Startfehler lassen die App geöffnet und werden an die EDV-Diagnose gegeben. Benutzer sehen einen kurzen Wiederholen-Dialog statt technischer Details oder einer behaupteten EDV-Verteilung.

Der Prozessstart verwendet `CreateProcess` über Rust `Command`, keinen `runas`-Aufruf. Der Installer läuft mit `RequestExecutionLevel user`, `/S /R /UPDATE` und wartet bis zu 30 Sekunden auf das Ende des alten App-Prozesses. Während dieses Übergangs wird kein Erfolg behauptet. Updates installieren oder aktualisieren WebView2 nicht nebenbei.

Abgelaufene Paketdateien werden nur aus dem eigenen Update-Zwischenspeicher entfernt. Die ursprüngliche MSI-Installation wird weiter vom Endpoint-Agent verwaltet. Es sollte keine weitere ältere MSI über neuere Benutzerkopien verteilt werden; deren Launcher bevorzugt die tatsächlich neuere EXE anhand ihrer Dateiversion.

## Einmalige Einführung

Die bereits veröffentlichte **0.1.47** enthält weiterhin die alte Sperre. Diese kann nicht durch ein neues Update-Manifest rückwirkend geändert werden. Auf betroffenen Firmen-PCs muss die erste korrigierte Version daher einmal über Biteno/Endpoint verteilt werden. Danach funktioniert der manuelle Button auch aus der korrigierten MSI. Auf privaten PCs kann die korrigierte Benutzer-EXE einmal installiert werden.

Windows-Rechte werden respektiert: AppLocker/WDAC, ein gesperrtes Benutzerverzeichnis, fehlender Speicher oder ein absichtlich als Administrator gestarteter Prozess können weiterhin eine Installation verhindern. Keine Software kann für diese Fälle einen erfolgreichen Selbstupdate garantieren. UAC wird dabei nicht angefordert; der Fehler bleibt in der Diagnose und die UI erlaubt einen erneuten Versuch.

## Reproduzierbare Tests

```powershell
node scripts/build-user-update-fixture.mjs
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/test-user-update-installer.ps1 -Installer "$PWD\test-results\updater-installer-fixture\target\release\bundle\nsis\DMH Update Fixture_0.1.48_x64-setup.exe"
```

Der Test läuft mit einem nicht erhöhten Token. Er installiert ausschließlich `DMH Update Fixture`, prüft alte geschützte Installationspfade, wartet auf den Vorgängerprozess, erhält vorhandene Testdaten, prüft neue Benutzerverknüpfungen/Neustart und wiederholt das Update. Anschließend entfernt er nur seine eigenen Testdateien und HKCU-Schlüssel. Es werden weder Outlook noch echte App-Daten oder MSI-Registrierungen verändert.

Zusätzlich: `cargo test --lib updates::`, `vitest run src/components/UpdateNotifier.test.tsx`, `playwright test e2e/update-flow.spec.ts`.

## Gepflegte Installer-Vorlage

`src-tauri/installer/user-installer.nsi` stammt aus **tauri-cli-v2.11.2 / tauri-bundler 2.9.2**. Die MIT-Lizenz liegt daneben. Anpassungen: keine MSI-Deinstallation, festes Benutzerziel, kontrollierte Prozessübergabe, keine WebView-Nebeninstallation im Updatemodus, Erneuerung der Benutzerverknüpfungen. Bei einem Tauri-CLI-Upgrade muss die Vorlage mit dem Upstream abgeglichen und der Installer-Test erneut ausgeführt werden.

Referenzen: [Tauri Windows Installer](https://v2.tauri.app/distribute/windows-installer/), [Microsoft: Installation Context](https://learn.microsoft.com/en-us/windows/win32/msi/installation-context).
