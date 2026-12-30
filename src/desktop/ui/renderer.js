const api=window.billDesktop, status=document.getElementById('status');
let loginGeneration=0;
function clearLogin(){document.getElementById('authorization').hidden=true;document.getElementById('login-code').textContent='';}
async function pollLogin(generation){
    if(generation!==loginGeneration)return;
    try{
        const result=await api.pollLogin();
        if(generation!==loginGeneration)return;
        if(result.pending){setTimeout(()=>pollLogin(generation),3000);return;}
        clearLogin();status.textContent='浏览器授权成功，请在新窗口中继续登录。';
    }catch{if(generation===loginGeneration){clearLogin();status.textContent='授权已取消、过期或不可用，请重新发起。';}}
}
function loginButton(profile){
    const login=document.createElement('button');login.textContent='浏览器登录';
    login.onclick=()=>perform(async()=>{
        const generation=++loginGeneration;await api.cancelLogin();clearLogin();
        const result=await api.login(profile.id);
        document.getElementById('authorization').hidden=false;document.getElementById('login-code').textContent=result.userCode;
        status.textContent='已打开系统浏览器，密码填充和二步验证在浏览器内完成。';
        setTimeout(()=>pollLogin(generation),3000);
    });
    return login;
}
function standbyButton(profile){
    const button=document.createElement('button');button.textContent='核验备用';button.disabled=!profile.standby;button.unavailable=!profile.standby;
    button.onclick=()=>perform(async()=>{
        const state=await api.inspectStandby(profile.id);
        status.textContent=`备用节点 ${state.nodeId}，账本 ${state.ledgerId}，版本 ${state.epoch}。`;
        if(!state.writable || state.activeRequests){status.textContent+=' 尚不可切换：节点不可写或当前仍有写入请求。客户端不会提升数据库。';return;}
        if(!window.confirm('备用节点身份已核验。请先在行动中心核对所有未确定的写入；切换不会自动重发请求。Passkey 仍需稳定 HTTPS 登录域。确认已核对并打开备用节点？'))return;
        await api.openStandby(profile.id);status.textContent='已打开同账本备用节点；未复制其他 origin 的凭据，也未重发写入。';
    });return button;
}
document.getElementById('cancel-login').onclick=()=>perform(async()=>{++loginGeneration;await api.cancelLogin();clearLogin();status.textContent='已取消客户端授权。';});
async function perform(action){document.querySelectorAll('button').forEach(b=>b.disabled=true);try{await action();}catch{status.textContent='操作未完成，请检查服务器地址、网络或本地配置。未切换服务器或重发业务请求。';}finally{document.querySelectorAll('button').forEach(b=>b.disabled=!!b.unavailable);}}
function render(profiles){const box=document.getElementById('profiles');box.replaceChildren();if(!profiles.length){box.textContent='尚未保存服务器';return;}for(const profile of profiles){const row=document.createElement('div');row.className='profile';const info=document.createElement('div'),name=document.createElement('strong'),address=document.createElement('p');name.textContent=profile.name;address.textContent=profile.primary;info.append(name,address);const open=document.createElement('button');open.textContent='连接';open.onclick=()=>perform(async()=>{await api.open(profile.id);status.textContent='已打开独立服务器窗口';});const remove=document.createElement('button');remove.textContent='移除';remove.onclick=()=>perform(async()=>{if(window.confirm('只移除此地址配置，不删除服务器数据或登录状态。继续？'))render(await api.remove(profile.id));});row.append(info,open,loginButton(profile),standbyButton(profile),remove);box.append(row);}}
document.getElementById('profile-form').onsubmit=event=>{event.preventDefault();perform(async()=>{render(await api.save({name:document.getElementById('name').value,primary:document.getElementById('primary').value,standby:document.getElementById('standby').value}));event.target.reset();status.textContent='服务器配置已保存';});};
document.getElementById('probe').onclick=()=>perform(async()=>{const result=await api.probe(document.getElementById('primary').value);status.textContent=result.ready?'服务器已就绪':'服务器尚未就绪（HTTP '+result.status+'）';});
perform(async()=>render(await api.list()));
