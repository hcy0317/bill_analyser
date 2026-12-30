import { describe, test, expect } from '@jest/globals';
import { desktopAuthorizationTarget, validateExternalLogin } from '../../../src/web/src/lib/desktopAuth';

describe('desktop authorization boundaries', () => {
    test('post-login continuation only permits the fixed approval page', () => {
        expect(desktopAuthorizationTarget('a'.repeat(43))).toEqual({path:'/desktop-authorize',query:{request:'a'.repeat(43)}});
        for(const value of [undefined, ['a'.repeat(43)], 'https://evil.test', '../x', 'a'.repeat(44)]) expect(desktopAuthorizationTarget(value)).toBe('/');
    });
    test('external login preserves local lock and rejects incomplete authentication', () => {
        const result={token:'access',refreshToken:'refresh',need2FA:false,user:{username:'alice'}};
        expect(()=>validateExternalLogin(result,false,false,null)).not.toThrow();
        expect(()=>validateExternalLogin(result,true,true,'alice')).not.toThrow();
        expect(()=>validateExternalLogin(result,true,false,null)).toThrow();
        expect(()=>validateExternalLogin(result,true,true,'bob')).toThrow();
        for(const bad of [{}, {...result,need2FA:true}, {...result,user:null}, {...result,refreshToken:''}]) expect(()=>validateExternalLogin(bad,false,false,null)).toThrow();
    });
});
