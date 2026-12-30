<template>
    <v-container class="py-12">
        <v-card class="mx-auto pa-4 pa-sm-8" max-width="560" variant="outlined">
            <v-card-text>
                <div class="text-overline mb-2">Bill Analyser</div>
                <h1 class="text-h4 mb-4">完成客户端登录</h1>
                <p class="text-body-1 mb-6">浏览器已完成验证。继续将授权保存到当前服务器的独立客户端会话。</p>
                <p class="text-body-2 mb-4 text-break">{{ origin }}</p>
                <v-btn variant="tonal" :disabled="!proof || busy" :loading="busy" @click="complete">继续登录</v-btn>
                <v-btn variant="text" class="ms-3" to="/login">返回登录</v-btn>
                <p class="text-body-2 mt-4" role="status" aria-live="polite">{{ message }}</p>
            </v-card-text>
        </v-card>
    </v-container>
</template>
<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue';
import { useRouter } from 'vue-router';
import { useRootStore } from '@/stores';
import { useSettingsStore } from '@/stores/setting';
import { isUserUnlocked } from '@/lib/userstate';
import api, { type DesktopProof } from '@/lib/services/desktopAuth';
const router=useRouter(), root=useRootStore(), settings=useSettingsStore();
const origin=window.location.origin, proof=ref<DesktopProof>(), busy=ref(false), message=ref('等待客户端授权。若已过期，请回到服务器选择窗口重新发起。');
const bridge=window as Window & {__billDesktopProof?:DesktopProof};
function receive(){
    const value=bridge.__billDesktopProof;delete bridge.__billDesktopProof;
    if(value && /^[\w-]{43}$/.test(value.requestId) && /^[\w-]{43}$/.test(value.verifier)){proof.value=value;message.value='授权仅可使用一次，请在五分钟内继续。';}
}
onMounted(()=>{window.addEventListener('bill-desktop-proof',receive);receive();});
onUnmounted(()=>{window.removeEventListener('bill-desktop-proof',receive);delete bridge.__billDesktopProof;proof.value=undefined;});
async function complete(){
    if(!proof.value || busy.value)return;
    if(settings.appSettings.applicationLock && !isUserUnlocked()){message.value='请先通过原有方式解锁客户端，再重新发起浏览器授权。';return;}
    busy.value=true;
    const value=proof.value;proof.value=undefined;
    try{const response=await api.exchange(value);if(!response.data.success)throw Error();root.completeExternalLogin(response.data.result);await router.replace('/');}
    catch{message.value='未完成登录：授权可能已过期，或当前应用锁属于另一账户。请解锁或退出当前账户后重新发起。';}
    finally{busy.value=false;}
}
</script>
