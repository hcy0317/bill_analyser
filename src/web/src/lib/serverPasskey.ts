type DescriptorJSON=Omit<PublicKeyCredentialDescriptor,'id'> & {id:string};
export interface RegistrationOptionsJSON {publicKey:Omit<PublicKeyCredentialCreationOptions,'challenge'|'user'|'excludeCredentials'> & {challenge:string;user:Omit<PublicKeyCredentialUserEntity,'id'> & {id:string};excludeCredentials?:DescriptorJSON[]}}
export interface AuthenticationOptionsJSON {publicKey:Omit<PublicKeyCredentialRequestOptions,'challenge'|'allowCredentials'> & {challenge:string;allowCredentials?:DescriptorJSON[]}}

function decode(value:string):ArrayBuffer{
    if(!/^[A-Za-z0-9_-]+$/.test(value))throw Error('无效的服务端验证请求');
    const binary=atob(value.replace(/-/g,'+').replace(/_/g,'/'));
    return Uint8Array.from(binary,char=>char.charCodeAt(0)).buffer;
}
function encode(value:ArrayBuffer):string{
    return btoa(Array.from(new Uint8Array(value),byte=>String.fromCharCode(byte)).join('')).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
}
function publicCredential(value:Credential|null):PublicKeyCredential{
    if(!value || value.type!=='public-key')throw Error('未完成设备验证');
    return value as unknown as PublicKeyCredential;
}
export async function createServerPasskey(options:RegistrationOptionsJSON){
    const input=options.publicKey;
    const credential=publicCredential(await navigator.credentials.create({publicKey:{...input,challenge:decode(input.challenge),user:{...input.user,id:decode(input.user.id)},excludeCredentials:input.excludeCredentials?.map(item=>({...item,id:decode(item.id)}))}}));
    const response=credential.response as AuthenticatorAttestationResponse;
    return {id:credential.id,rawId:encode(credential.rawId),type:'public-key',extensions:credential.getClientExtensionResults(),response:{clientDataJSON:encode(response.clientDataJSON),attestationObject:encode(response.attestationObject),transports:response.getTransports?.() ?? []}};
}
export async function authenticateServerPasskey(options:AuthenticationOptionsJSON){
    const input=options.publicKey;
    const credential=publicCredential(await navigator.credentials.get({publicKey:{...input,challenge:decode(input.challenge),allowCredentials:input.allowCredentials?.map(item=>({...item,id:decode(item.id)}))}}));
    const response=credential.response as AuthenticatorAssertionResponse;
    return {id:credential.id,rawId:encode(credential.rawId),type:'public-key',extensions:credential.getClientExtensionResults(),response:{clientDataJSON:encode(response.clientDataJSON),authenticatorData:encode(response.authenticatorData),signature:encode(response.signature),userHandle:response.userHandle?encode(response.userHandle):null}};
}
