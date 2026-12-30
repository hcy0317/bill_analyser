import {ref} from 'vue';
import api,{type ServerCredentials} from '@/lib/services/serverCredentials';
import {createServerPasskey} from '@/lib/serverPasskey';
import {consumeTailscaleOidcQueryParam,redirectToTailscaleOidcAuthorization} from '@/lib/tailscaleOidcRedirect';
type PendingAction={kind:'remove';id:string;label:string}|{kind:'bind'|'unbind'|'oidcBind'|'oidcUnbind';label:string};
export function useServerCredentials(platform:'desktop'|'mobile'='desktop'){
    const data=ref<ServerCredentials>(),loading=ref(false),busy=ref(false),message=ref('');
    const password=ref(''),passcode=ref(''),name=ref('我的设备'),pending=ref<PendingAction|null>(null);
    async function load(){
        loading.value=true;
        try{const response=await api.list();if(!response.data.success)throw Error();data.value=response.data.result;}
        catch{message.value='无法读取登录方式，请重试。';}
        finally{loading.value=false;}
    }
    async function handleOidcBindCallback(){
        const status=consumeTailscaleOidcQueryParam('tailscaleOidcBind');
        if(status==='success'){message.value='Tailscale OIDC 身份已绑定。';await load();}
        else if(status==='error'){message.value='未完成 Tailscale OIDC 绑定：请确认该身份未被其他账户占用，或重新验证后重试。';await load();}
    }
    async function mutate(action:(proof:string)=>Promise<boolean|void>){
        if(busy.value || !data.value || (!password.value && !passcode.value))return;
        busy.value=true;message.value='';
        try{
            const verified=await api.stepUp(password.value,passcode.value);
            if(!verified.data.success || !verified.data.result.stepUpToken)throw Error();
            const redirected=await action(verified.data.result.stepUpToken);pending.value=null;
            if(!redirected){message.value='登录方式已更新。已登录的其他设备请在会话管理中单独退出。';await load();}
        }catch{message.value='未完成操作：请检查验证信息、取消的设备提示或服务器配置，然后重试。';}
        finally{password.value='';passcode.value='';busy.value=false;}
    }
    async function register(){
        if(!name.value.trim() || !data.value?.passkeyAvailable)return;
        await mutate(async proof=>{
            const start=await api.registerStart(name.value.trim(),proof);if(!start.data.success)throw Error();
            const credential=await createServerPasskey(start.data.result.options);
            const finish=await api.registerFinish(start.data.result.requestId,credential);
            if(!finish.data.success || !finish.data.result)throw Error();
        });
    }
    async function confirm(){
        const action=pending.value;if(!action)return;
        await mutate(async proof=>{
            if(action.kind==='oidcBind'){
                const start=await api.tailscaleOidcBindStart(proof,platform);
                if(!start.data.success || !start.data.result?.authorizationUrl)throw Error();
                redirectToTailscaleOidcAuthorization(start.data.result.authorizationUrl);
                return true;
            }
            const response=action.kind==='remove'?await api.remove(action.id,proof):action.kind==='bind'?await api.bind(proof):action.kind==='oidcUnbind'?await api.tailscaleOidcUnbind(proof):await api.unbind(proof);
            if(!response.data.success || !response.data.result)throw Error();
            return false;
        });
    }
    return {data,loading,busy,message,password,passcode,name,pending,load,register,confirm,handleOidcBindCallback};
}
