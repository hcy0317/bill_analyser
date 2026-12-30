import {jest,test,expect,beforeEach} from '@jest/globals';
const mockCreate=jest.fn<(...args:any[])=>Promise<any>>(),mockGet=jest.fn<(...args:any[])=>Promise<any>>();
import { createServerPasskey, authenticateServerPasskey } from '../../../src/web/src/lib/serverPasskey';
beforeEach(()=>{Object.defineProperty(globalThis,'navigator',{configurable:true,value:{credentials:{create:mockCreate,get:mockGet}}});jest.clearAllMocks();});
test('server challenge options decode without replacing origin, rp or user-verification policy',async()=>{
 const bytes=new Uint8Array([1,2,3]).buffer;
 const credential={id:'AQID',rawId:bytes,type:'public-key',getClientExtensionResults:()=>({}),response:{clientDataJSON:bytes,attestationObject:bytes,getTransports:()=>['internal']}};
 mockCreate.mockResolvedValue(credential);
 const result=await createServerPasskey({publicKey:{challenge:'AQID',rp:{id:'bill.example',name:'Bill'},user:{id:'AQID',name:'alice',displayName:'Alice'},pubKeyCredParams:[{type:'public-key',alg:-7}],excludeCredentials:[{id:'BAUG',type:'public-key'}],authenticatorSelection:{userVerification:'required'}}});
 expect(result.response.attestationObject).toBe('AQID');expect(result.response.clientDataJSON).toBe('AQID');expect(result.rawId).toBe('AQID');
 const sent=mockCreate.mock.calls[0]![0];expect(new Uint8Array(sent.publicKey.challenge)).toEqual(new Uint8Array([1,2,3]));expect(sent.publicKey.authenticatorSelection.userVerification).toBe('required');
 mockGet.mockResolvedValue({...credential,response:{clientDataJSON:bytes,authenticatorData:bytes,signature:bytes,userHandle:null}});
 const assertion=await authenticateServerPasskey({publicKey:{challenge:'AQID',rpId:'bill.example',allowCredentials:[{id:'AQID',type:'public-key'}],userVerification:'required'}});
 expect(assertion.response.signature).toBe('AQID');expect(assertion.response.userHandle).toBeNull();
 mockGet.mockResolvedValue(null);await expect(authenticateServerPasskey({publicKey:{challenge:'AQID'}})).rejects.toThrow();
 mockCreate.mockResolvedValue(null);await expect(createServerPasskey({publicKey:{challenge:'AQID',rp:{name:'Bill'},user:{id:'AQID',name:'a',displayName:'a'},pubKeyCredParams:[]}})).rejects.toThrow();
});
