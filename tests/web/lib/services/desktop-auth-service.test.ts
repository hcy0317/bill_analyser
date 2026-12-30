import {jest,test,expect} from '@jest/globals';
const mockGet=jest.fn(),mockPost=jest.fn();
jest.mock('axios',()=>({__esModule:true,default:{get:(...args:unknown[])=>mockGet(...args),post:(...args:unknown[])=>mockPost(...args)}}));
import api from '../../../../src/web/src/lib/services/desktopAuth';
test('desktop auth service uses fixed same-origin API contracts',()=>{
 api.request('request');expect(mockGet).toHaveBeenCalledWith('auth/desktop/request',{params:{requestId:'request'}});
 api.approve('request','code',false);expect(mockPost).toHaveBeenCalledWith('auth/desktop/approve',{requestId:'request',userCode:'code',approve:false});
 api.exchange({requestId:'request',verifier:'proof'});expect(mockPost).toHaveBeenCalledWith('auth/desktop/exchange',{requestId:'request',verifier:'proof'});
});
