<template>
    <v-container class="py-12">
        <v-card class="mx-auto pa-4 pa-sm-8" max-width="560" variant="outlined">
            <v-card-text>
                <div class="text-overline mb-2">Bill Analyser</div>
                <h1 class="text-h4 mb-4">授权桌面客户端</h1>
                <p class="text-body-1 mb-6">仅当你刚刚在自己的客户端发起登录时继续。请核对服务器地址，并输入客户端窗口显示的核对码。</p>
                <p class="text-body-2 mb-4 text-break">{{ origin }}</p>
                <v-btn v-if="!loggedIn" variant="tonal" :to="{path:'/login',query:{desktopRequest:requestId}}">登录后继续</v-btn>
                <v-btn v-else-if="!unlocked" variant="tonal" :to="{path:'/unlock',query:{desktopRequest:requestId}}">解锁后继续</v-btn>
                <v-form v-else-if="available && !done" @submit.prevent="decide(true)">
                    <p class="text-body-2 mb-4">{{ clientName }}</p>
                    <v-text-field v-model="code" label="客户端核对码" maxlength="12" autocomplete="off" variant="outlined" :disabled="busy" />
                    <div class="d-flex flex-wrap gap-3">
                        <v-btn type="submit" variant="tonal" :disabled="!validCode || busy" :loading="busy">允许登录</v-btn>
                        <v-btn variant="text" :disabled="!validCode || busy" @click="decide(false)">拒绝</v-btn>
                    </div>
                </v-form>
                <p class="text-body-2 mt-4" role="status" aria-live="polite">{{ message }}</p>
            </v-card-text>
        </v-card>
    </v-container>
</template>
<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useRoute } from 'vue-router';
import { isUserLogined, isUserUnlocked } from '@/lib/userstate';
import api from '@/lib/services/desktopAuth';
const route=useRoute();
const requestId=typeof route.query['request']==='string'?route.query['request']:'';
const origin=window.location.origin;
const loggedIn=isUserLogined(), unlocked=isUserUnlocked();
const code=ref(''), clientName=ref(''), message=ref(''), available=ref(false), busy=ref(false), done=ref(false);
const validCode=computed(()=>/^[a-fA-F0-9]{12}$/.test(code.value));
onMounted(async()=>{
    if(!/^[\w-]{43}$/.test(requestId)){message.value='授权链接无效，请从客户端重新发起。';return;}
    if(!loggedIn || !unlocked)return;
    try {const response=await api.request(requestId);if(!response.data.success)throw Error();clientName.value=response.data.result.clientName;available.value=true;}
    catch {message.value='授权已过期或不可用，请从客户端重新发起。';}
});
async function decide(approve:boolean){
    if(busy.value || !validCode.value)return;
    busy.value=true;message.value='';
    try{const response=await api.approve(requestId,code.value,approve);if(!response.data.success || !response.data.result)throw Error();done.value=true;code.value='';message.value=approve?'已授权。请返回客户端完成登录。':'已拒绝，此请求不可再使用。';}
    catch{message.value='核对码不正确或授权已失效。请检查客户端，不要使用他人提供的核对码。';}
    finally{busy.value=false;}
}
</script>
