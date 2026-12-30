const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('billDesktop', Object.freeze({
    list: () => ipcRenderer.invoke('profiles:list'),
    save: profile => ipcRenderer.invoke('profiles:save', profile),
    remove: id => ipcRenderer.invoke('profiles:remove', id),
    open: id => ipcRenderer.invoke('profiles:open', id),
    login: id => ipcRenderer.invoke('login:start', id),
    pollLogin: () => ipcRenderer.invoke('login:poll'),
    cancelLogin: () => ipcRenderer.invoke('login:cancel'),
    inspectStandby: id => ipcRenderer.invoke('profiles:inspect-standby',id),
    openStandby: id => ipcRenderer.invoke('profiles:open-standby',{id,reviewed:true}),
    probe: origin => ipcRenderer.invoke('profiles:probe', origin)
}));
