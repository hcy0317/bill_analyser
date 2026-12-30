const electron = require('electron');
const profileDirectory = process.argv.find(value => value.startsWith('--user-data-dir='));
if (profileDirectory) electron.app.setPath('userData', require('node:path').resolve(profileDirectory.slice('--user-data-dir='.length)));
if (!electron.app.requestSingleInstanceLock()) electron.app.quit();
else {
    electron.app.whenReady().then(async () => {
        const { startDesktop } = await import('./lib/application.mjs');
        await startDesktop(electron, __dirname);
    }).catch(() => { electron.dialog.showErrorBox('Bill Analyser', '客户端无法启动，请检查本地配置与目录权限。'); electron.app.quit(); });
    electron.app.on('window-all-closed', () => electron.app.quit());
}
