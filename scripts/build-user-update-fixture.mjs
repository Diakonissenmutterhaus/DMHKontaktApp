// Builds only an isolated, dependency-free test executable and its installer.
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const fixture = path.join(repo, 'test-results', 'updater-installer-fixture');
const app = path.join(fixture, 'src-tauri');
mkdirSync(path.join(app, 'src'), { recursive: true });
mkdirSync(path.join(fixture, 'dist'), { recursive: true });
writeFileSync(path.join(fixture, 'dist', 'index.html'), 'Update fixture');
writeFileSync(path.join(app, 'Cargo.toml'), '[package]\nname="dmh-update-fixture"\nversion="0.1.48"\nedition="2021"\n[workspace]\n');
writeFileSync(path.join(app, 'src', 'main.rs'), '#![windows_subsystem="windows"]\nfn main(){let p=std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("DMH Update Fixture").join("launched.txt"); std::fs::write(p,"fixture launched").unwrap();}');
writeFileSync(path.join(app, 'tauri.conf.json'), JSON.stringify({
  productName: 'DMH Update Fixture', version: '0.1.48', identifier: 'de.dmh.updatertest',
  build: { frontendDist: '../dist' },
  bundle: {
    active: true, targets: ['nsis'], icon: [path.join(repo, 'src-tauri/icons/icon.ico')],
    publisher: 'DMH Update Test', createUpdaterArtifacts: false,
    windows: { allowDowngrades: false, certificateThumbprint: null, webviewInstallMode: { type: 'skip' },
      nsis: { installMode: 'currentUser', template: path.join(repo, 'src-tauri/installer/user-installer.nsi') } },
  },
}, null, 2));
const options = { cwd: app, stdio: 'inherit', windowsHide: true, env: { ...process.env, CARGO_TARGET_DIR: path.join(fixture, 'target') } };
execFileSync('cargo', ['build', '--release'], options);
execFileSync(process.execPath, [path.join(repo, 'node_modules/@tauri-apps/cli/tauri.js'), 'bundle', '--bundles', 'nsis', '--no-sign', '--ci'], options);
console.log(path.join(fixture, 'target/release/bundle/nsis/DMH Update Fixture_0.1.48_x64-setup.exe'));
