import {normalizeOrigin} from './profiles.mjs';
const uuid=/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
export function validateCluster(value){
    if(!value || !uuid.test(value.ledgerId) || !Number.isSafeInteger(value.epoch) || value.epoch<1 || typeof value.managed!=='boolean' || typeof value.writable!=='boolean' || typeof value.inRecovery!=='boolean')throw Error('服务器未提供有效的账本身份');
    for(const key of ['nodeId','activeNodeId'])if(value[key]!==null && (typeof value[key]!=='string' || !/^[\w.-]{1,80}$/.test(value[key])))throw Error('服务器节点身份无效');
    return {...value,publicOrigin:value.publicOrigin?normalizeOrigin(value.publicOrigin):null};
}
export function checkClusterTarget(profile,value,target,{allowReadOnly=false}={}){
    const node=validateCluster(value);
    if(target==='standby' && (!profile.ledgerId || !node.managed))throw Error('备用切换需要已绑定账本和受管理节点');
    if(profile.ledgerId && profile.ledgerId!==node.ledgerId)throw Error('目标不属于已绑定账本');
    if(profile.epoch && (node.epoch<profile.epoch || (node.epoch===profile.epoch && (profile.lastNodeId??null)!==node.activeNodeId)))throw Error('节点版本落后或活动节点发生分歧');
    if(profile.identityOrigin && profile.identityOrigin!==node.publicOrigin)throw Error('节点的稳定登录域不一致');
    if(!allowReadOnly && (!node.writable || node.inRecovery || (node.managed && node.nodeId!==node.activeNodeId)))throw Error('目标节点尚不可写；客户端不会提升数据库');
    return {ledgerId:node.ledgerId,epoch:node.epoch,lastNodeId:node.activeNodeId,identityOrigin:node.publicOrigin};
}
export async function fetchCluster(value,fetcher=fetch){
    const origin=normalizeOrigin(value);
    const response=await fetcher(origin+'/api/system/cluster',{redirect:'error',signal:AbortSignal.timeout(8000)});
    if(response.status===404){await response.body?.cancel();return null;}
    if(!response.ok || !response.body)throw Error('无法读取服务器节点状态');
    const reader=response.body.getReader(),chunks=[];let bytes=0;
    try{for(;;){const chunk=await reader.read();if(chunk.done)break;bytes+=chunk.value.byteLength;if(bytes>65536)throw Error('节点响应超出限制');chunks.push(chunk.value);}}finally{await reader.cancel();}
    const envelope=JSON.parse(Buffer.concat(chunks).toString('utf8'));
    if(envelope.success!==true)throw Error('节点状态不可用');
    return validateCluster(envelope.result);
}

export function monitorMutations(session,origin){
    const active=new Set();let serial=0,uncertain=false,paused=false;
    const mutating=details=>!['GET','HEAD','OPTIONS'].includes(details.method);
    session.webRequest.onBeforeRequest({urls:[origin+'/api/*']},(details,callback)=>{if(mutating(details)){if(paused){callback({cancel:true});return;}active.add(details.id);serial++;}callback({});});
    session.webRequest.onCompleted({urls:[origin+'/api/*']},details=>{if(active.delete(details.id)){serial++;if(details.statusCode>=500)uncertain=true;}});
    session.webRequest.onErrorOccurred({urls:[origin+'/api/*']},details=>{if(active.delete(details.id)){serial++;uncertain=true;}});
    return {snapshot:()=>({active:active.size,serial,uncertain}),reviewed:()=>{uncertain=false;},pause:()=>{if(paused || active.size)throw Error('仍有写入请求或切换进行中');paused=true;return ()=>{paused=false;};}};
}
