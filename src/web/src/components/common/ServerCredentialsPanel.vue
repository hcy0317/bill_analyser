<template>
    <section class="server-credentials">
        <h3>Passkey / Windows Hello 与 Tailscale</h3>
        <p>这里管理服务端登录凭据；本地应用锁不受影响。请保留密码和二步验证恢复码作为备用登录方式。</p>
        <button type="button" :disabled="busy || loading" @click="load">{{ loading ? '读取中…' : '查看登录方式' }}</button>
        <template v-if="data">
            <h4>Passkey / Windows Hello</h4>
            <p v-if="!data.passkeyAvailable">管理员需要配置稳定的 HTTPS 服务地址后才能登记。容灾切换应保留同一个登录域名。</p>
            <ul v-if="data.passkeys.length">
                <li v-for="key in data.passkeys" :key="key.id"><span>{{ key.name }}</span><button type="button" :disabled="busy" @click="pending={kind:'remove',id:key.id,label:key.name}">移除</button></li>
            </ul>
            <p v-else>尚未登记设备或安全密钥。</p>
            <label v-if="data.passkeyAvailable">设备名称<input v-model="name" maxlength="100" autocomplete="off" :disabled="busy" /></label>
            <h4>Tailscale 身份</h4>
            <p>{{ data.tailscaleIdentity ? `已绑定：${data.tailscaleIdentity}` : '尚未绑定' }}</p>
            <button v-if="data.tailscaleIdentity" type="button" :disabled="busy" @click="pending={kind:'unbind',label:data.tailscaleIdentity}">解除绑定</button>
            <button v-else-if="data.trustedTailscaleIdentity" type="button" :disabled="busy" @click="pending={kind:'bind',label:data.trustedTailscaleIdentity}">绑定当前 Tailscale 身份</button>
            <p v-else>请通过管理员配置的可信 Tailscale 入口访问。普通客户端身份头不能用于登录。</p>
            <h4>Tailscale OIDC 身份</h4>
            <p>{{ data.tailscaleOidcIdentity ? `已绑定：${data.tailscaleOidcIdentity}` : '尚未绑定' }}</p>
            <button v-if="data.tailscaleOidcIdentity" type="button" :disabled="busy" @click="pending={kind:'oidcUnbind',label:data.tailscaleOidcIdentity}">解除 OIDC 绑定</button>
            <button v-else-if="data.tailscaleOidcAvailable" type="button" :disabled="busy" @click="pending={kind:'oidcBind',label:'Tailscale OIDC'}">绑定 Tailscale OIDC 身份</button>
            <p v-else>管理员配置 Tailscale OIDC Issuer、Client ID 与稳定 HTTPS 服务地址后可在此绑定。</p>
            <div class="credential-verification">
                <p>变更前请填写当前密码，或填写已启用的二步验证码。</p>
                <label>当前密码<input v-model="password" type="password" autocomplete="current-password" :disabled="busy" /></label>
                <label>二步验证码（可替代密码）<input v-model="passcode" autocomplete="one-time-code" inputmode="numeric" :disabled="busy" /></label>
                <button v-if="data.passkeyAvailable && !pending" type="button" :disabled="busy || (!password && !passcode) || !name.trim()" @click="register">登记 Passkey / Windows Hello</button>
            </div>
            <div v-if="pending" class="credential-confirmation">
                <p>确认{{ pending.kind==='remove'?'移除凭据':(pending.kind==='bind' || pending.kind==='oidcBind')?'绑定身份':'解除绑定' }}：{{ pending.label }}？</p>
                <button type="button" :disabled="busy || (!password && !passcode)" @click="confirm">确认</button>
                <button type="button" :disabled="busy" @click="pending=null">取消</button>
            </div>
        </template>
        <p role="status" aria-live="polite">{{ message }}</p>
    </section>
</template>
<script setup lang="ts">
import {onMounted} from 'vue';
import {useServerCredentials} from '@/views/base/users/useServerCredentials';
const props=defineProps<{platform?:'desktop'|'mobile'}>();
const {data,loading,busy,message,password,passcode,name,pending,load,register,confirm,handleOidcBindCallback}=useServerCredentials(props.platform??'desktop');
onMounted(()=>{void handleOidcBindCallback();});
</script>
<style scoped>
.server-credentials {padding:1.25rem;line-height:1.6;color:inherit}
h3,h4 {font-weight:500;margin:0 0 .75rem} h4 {margin-top:1.5rem}
p {font-size:.9rem;margin:.5rem 0 1rem} label {display:block;font-size:.9rem;margin:.75rem 0}
input {display:block;width:100%;max-width:28rem;box-sizing:border-box;background:transparent;color:inherit;border:1px solid color-mix(in srgb,currentColor 24%,transparent);border-radius:.375rem;padding:.625rem;font:inherit}
button {background:transparent;color:inherit;font:inherit;font-size:.875rem;border:1px solid color-mix(in srgb,currentColor 28%,transparent);border-radius:.375rem;padding:.45rem .8rem;margin:.25rem .5rem .25rem 0;cursor:pointer}
button:disabled {opacity:.45;cursor:default} button:focus-visible,input:focus-visible {outline:2px solid currentColor;outline-offset:2px}
ul {list-style:none;padding:0} li {display:flex;align-items:center;justify-content:space-between;gap:1rem;border-bottom:1px solid color-mix(in srgb,currentColor 12%,transparent);padding:.5rem 0}
li span {min-width:0;overflow-wrap:anywhere} li button {flex:0 0 auto;width:auto}
.credential-verification,.credential-confirmation {margin-top:1.25rem;padding-top:1rem;border-top:1px solid color-mix(in srgb,currentColor 12%,transparent)}
</style>
