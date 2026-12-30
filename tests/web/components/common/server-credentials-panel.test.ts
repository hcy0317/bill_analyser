import {jest,test,expect} from '@jest/globals';
import {mountWithHostRenderer,collectHostCallbacks} from '../../helpers/hostRenderer';
const mockVue=jest.requireActual<any>('vue');
let mockState:any;
const mockUseServerCredentials=jest.fn((..._args:any[])=>mockState);
jest.mock('vue',()=>({...jest.requireActual<any>('vue'),vModelText:{}}));
jest.mock('@/views/base/users/useServerCredentials',()=>({useServerCredentials:(...args:any[])=>mockUseServerCredentials(...args)}));
const Component=jest.requireActual<any>('@/components/common/ServerCredentialsPanel.vue').default;
test('credential panel exposes explicit confirmation and editable verification inputs',async()=>{
 mockUseServerCredentials.mockClear();
 mockState={data:mockVue.ref({passkeys:[{id:'key',name:'Hello'}],tailscaleIdentity:null,trustedTailscaleIdentity:'alice@example.test',passkeyAvailable:true,tailscaleOidcIdentity:null,tailscaleOidcAvailable:true}),loading:mockVue.ref(false),busy:mockVue.ref(false),message:mockVue.ref(''),password:mockVue.ref(''),passcode:mockVue.ref(''),name:mockVue.ref('device'),pending:mockVue.ref(null),load:jest.fn(),register:jest.fn(),confirm:jest.fn(),handleOidcBindCallback:jest.fn()};
 const mounted=mountWithHostRenderer(Component);
 expect(mockUseServerCredentials).toHaveBeenCalledWith('desktop');
 expect(mockState.handleOidcBindCallback).toHaveBeenCalledTimes(1);
 const first=collectHostCallbacks(mounted.root);for(const event of first)await event.callback(event.name==='onUpdate:modelValue'?'value':{});
 expect(mockState.load).toHaveBeenCalled();expect(mockState.register).toHaveBeenCalled();expect(mockState.pending.value.kind).toBe('oidcBind');
 await mockVue.nextTick();for(const event of collectHostCallbacks(mounted.root)){if(event.name==='onClick')await event.callback();}expect(mockState.confirm).toHaveBeenCalled();
 mockState.data.value.tailscaleIdentity='alice@example.test';mockState.data.value.tailscaleOidcIdentity='alice@example.ts.net';await mockVue.nextTick();for(const event of collectHostCallbacks(mounted.root)){if(event.name==='onClick')await event.callback();}
 expect(mockState.pending.value).toEqual({kind:'oidcUnbind',label:'alice@example.ts.net'});
 await mockVue.nextTick();for(const event of collectHostCallbacks(mounted.root)){if(event.name==='onClick')await event.callback();}expect(mockState.pending.value).toBeNull();
 mockState.data.value.tailscaleOidcIdentity=null;mockState.data.value.tailscaleOidcAvailable=false;await mockVue.nextTick();
 expect(mockState.password.value).toBe('value');expect(mockState.passcode.value).toBe('value');mounted.app.unmount();
 const mobileMounted=mountWithHostRenderer(Component,{platform:'mobile'});
 expect(mockUseServerCredentials).toHaveBeenLastCalledWith('mobile');
 mobileMounted.app.unmount();
});
