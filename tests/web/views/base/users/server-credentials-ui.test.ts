import {jest,beforeEach,test,expect} from '@jest/globals';
const mockApi={list:jest.fn<(...args:any[])=>Promise<any>>(),stepUp:jest.fn<(...args:any[])=>Promise<any>>(),registerStart:jest.fn<(...args:any[])=>Promise<any>>(),registerFinish:jest.fn<(...args:any[])=>Promise<any>>(),remove:jest.fn<(...args:any[])=>Promise<any>>(),bind:jest.fn<(...args:any[])=>Promise<any>>(),unbind:jest.fn<(...args:any[])=>Promise<any>>(),tailscaleOidcBindStart:jest.fn<(...args:any[])=>Promise<any>>(),tailscaleOidcUnbind:jest.fn<(...args:any[])=>Promise<any>>()};
const mockCreate=jest.fn<(...args:any[])=>Promise<any>>();
const mockConsumeQuery=jest.fn<(name:string)=>string|null>(),mockRedirect=jest.fn<(url:string)=>void>();
jest.mock('@/lib/services/serverCredentials',()=>({__esModule:true,default:mockApi}));
jest.mock('@/lib/serverPasskey',()=>({createServerPasskey:(...args:any[])=>mockCreate(...args)}));
jest.mock('@/lib/tailscaleOidcRedirect',()=>({consumeTailscaleOidcQueryParam:(name:string)=>mockConsumeQuery(name),redirectToTailscaleOidcAuthorization:(url:string)=>mockRedirect(url)}));
import {useServerCredentials} from '../../../../../src/web/src/views/base/users/useServerCredentials';
beforeEach(()=>{jest.clearAllMocks();mockConsumeQuery.mockReturnValue(null);for(const fn of Object.values(mockApi))fn.mockResolvedValue({data:{success:true,result:true}});mockApi.list.mockResolvedValue({data:{success:true,result:{passkeys:[{id:'id',name:'Hello'}],passkeyAvailable:true,tailscaleIdentity:null,trustedTailscaleIdentity:'alice@example.test',tailscaleOidcIdentity:null,tailscaleOidcAvailable:true}}});mockApi.stepUp.mockResolvedValue({data:{success:true,result:{stepUpToken:'proof'}}});mockApi.registerStart.mockResolvedValue({data:{success:true,result:{requestId:'request',options:{}}}});mockApi.tailscaleOidcBindStart.mockResolvedValue({data:{success:true,result:{authorizationUrl:'https://idp.tailscale.com/bind'}}});mockCreate.mockResolvedValue({id:'credential'});});
test('credential management only writes after fresh verification and explicit confirmation',async()=>{
 const vm=useServerCredentials();await vm.load();expect(vm.data.value?.passkeys[0]?.name).toBe('Hello');
 await vm.register();expect(mockApi.stepUp).not.toHaveBeenCalled();vm.password.value='password';vm.name.value='Laptop';await vm.register();expect(mockApi.registerFinish).toHaveBeenCalledWith('request',{id:'credential'});expect(vm.password.value).toBe('');
 vm.pending.value={kind:'remove',id:'id',label:'Hello'};vm.passcode.value='123456';await vm.confirm();expect(mockApi.remove).toHaveBeenCalledWith('id','proof');expect(vm.pending.value).toBeNull();
 for(const kind of ['bind','unbind'] as const){vm.password.value='password';vm.pending.value={kind,label:'alice@example.test'};await vm.confirm();expect(mockApi[kind]).toHaveBeenCalledWith('proof');}
 await vm.confirm();expect(mockApi.stepUp).toHaveBeenCalledTimes(4);
});
test('failed loading or cancelled authenticator never invents a successful enrollment',async()=>{
 const vm=useServerCredentials();mockApi.list.mockRejectedValueOnce(Error());await vm.load();expect(vm.message.value).not.toBe('');await vm.load();
 vm.password.value='password';mockCreate.mockRejectedValueOnce(Error('cancel'));await vm.register();expect(mockApi.registerFinish).not.toHaveBeenCalled();expect(vm.busy.value).toBe(false);expect(vm.password.value).toBe('');
 vm.password.value='password';mockApi.stepUp.mockResolvedValueOnce({data:{success:false}});await vm.register();expect(vm.message.value).not.toBe('');
});
test('Tailscale OIDC bind redirects after step-up, unbind refreshes, and bind callbacks refresh status',async()=>{
 const vm=useServerCredentials('mobile');await vm.load();mockApi.list.mockClear();
 vm.password.value='password';vm.pending.value={kind:'oidcBind',label:'Tailscale OIDC'};await vm.confirm();
 expect(mockApi.tailscaleOidcBindStart).toHaveBeenCalledWith('proof','mobile');
 expect(mockRedirect).toHaveBeenCalledWith('https://idp.tailscale.com/bind');
 expect(vm.pending.value).toBeNull();expect(mockApi.list).not.toHaveBeenCalled();expect(vm.message.value).toBe('');
 vm.password.value='password';vm.pending.value={kind:'oidcBind',label:'Tailscale OIDC'};mockApi.tailscaleOidcBindStart.mockResolvedValueOnce({data:{success:false}});await vm.confirm();
 expect(vm.message.value).toContain('未完成操作');expect(vm.busy.value).toBe(false);
 vm.passcode.value='123456';vm.pending.value={kind:'oidcUnbind',label:'alice@example.ts.net'};await vm.confirm();
 expect(mockApi.tailscaleOidcUnbind).toHaveBeenCalledWith('proof');expect(mockApi.list).toHaveBeenCalledTimes(1);
 vm.passcode.value='123456';vm.pending.value={kind:'oidcUnbind',label:'alice@example.ts.net'};mockApi.tailscaleOidcUnbind.mockResolvedValueOnce({data:{success:false,result:false}});await vm.confirm();
 expect(vm.message.value).toContain('未完成操作');
 mockApi.list.mockClear();mockConsumeQuery.mockReturnValueOnce(null);await vm.handleOidcBindCallback();expect(mockApi.list).not.toHaveBeenCalled();
 mockConsumeQuery.mockReturnValueOnce('success');await vm.handleOidcBindCallback();expect(vm.message.value).toBe('Tailscale OIDC 身份已绑定。');expect(mockApi.list).toHaveBeenCalledTimes(1);
 mockConsumeQuery.mockReturnValueOnce('error');await vm.handleOidcBindCallback();expect(vm.message.value).toContain('未完成 Tailscale OIDC 绑定');expect(mockApi.list).toHaveBeenCalledTimes(2);
});
