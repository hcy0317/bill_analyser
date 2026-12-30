import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const vue = jest.requireActual('vue') as any;
const getScheduleOccurrences = jest.fn<(...args: any[]) => Promise<any>>();
const discoverScheduleOccurrences = jest.fn<(...args: any[]) => Promise<any>>();
const updateScheduleOccurrence = jest.fn<(...args: any[]) => Promise<any>>();
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { getScheduleOccurrences, discoverScheduleOccurrences, updateScheduleOccurrence } }));
import { useScheduleOccurrences } from '@/views/base/templates/useScheduleOccurrences.ts';
const result = (result: unknown) => ({ data: { success: true, result } });
const row = (id = 1, version = 1): any => ({ id,version,amountCents:12345,expectedDate:'2026-10-04',occurrenceDate:'2026-10-04',status:'pending',comment:'',templateSnapshot:{name:'rent',sourceCurrency:'CNY'} });
beforeEach(() => { jest.resetAllMocks(); getScheduleOccurrences.mockResolvedValue(result([row()])); updateScheduleOccurrence.mockResolvedValue(result(row(1,2))); discoverScheduleOccurrences.mockResolvedValue(result({created:0,invalidPlanIds:[],nextTemplateId:null,hasDateBacklog:false})); });
describe('scheduled occurrence source controller', () => {
    test('queues the source refresh requested after an overlapping actual-bill mutation', async () => {
        const state=useScheduleOccurrences(); let resolve!:(value:any)=>void;
        getScheduleOccurrences.mockImplementationOnce(()=>new Promise(r=>{resolve=r;})).mockResolvedValueOnce(result([row(1,2)]));
        const first=state.load(); await state.load(); resolve(result([row()])); await first;
        expect(getScheduleOccurrences).toHaveBeenCalledTimes(2); expect(state.items.value[0]?.version).toBe(2);
    });
    test('paginates, reports failed source envelopes and keeps prior rows on read failure', async () => {
        const state=useScheduleOccurrences();
        getScheduleOccurrences.mockResolvedValueOnce(result(Array.from({length:50},(_,index)=>row(index+1))));
        await state.load(); expect(state.hasMore.value).toBe(true);
        getScheduleOccurrences.mockResolvedValueOnce(result([row(51)])); await state.load(true);
        expect(getScheduleOccurrences).toHaveBeenLastCalledWith('active',50); expect(state.items.value).toHaveLength(51);
        getScheduleOccurrences.mockResolvedValueOnce({data:{success:false}}); await state.load(); expect(state.error.value).toBeTruthy(); expect(state.items.value).toHaveLength(51);
        discoverScheduleOccurrences.mockResolvedValueOnce({data:{success:false}}); await state.discover(); expect(state.error.value).toBeTruthy();
        updateScheduleOccurrence.mockResolvedValueOnce({data:{success:false}}); await state.changeStatus(row(),'skipped'); expect(state.error.value).toBeTruthy();
        await state.saveDraft(Number); expect(state.draft.value).toBeNull();
    });
    test('ignores late read and discovery, and does not edit during in-flight work', async () => {
        for(const operation of ['load','discover'] as const) {
            const scope=vue.effectScope(); const state=scope.run(()=>useScheduleOccurrences());
            let resolve!:(value:any)=>void;
            (operation==='load'?getScheduleOccurrences:discoverScheduleOccurrences).mockImplementationOnce(()=>new Promise(r=>{resolve=r;}));
            const work=state[operation](); state.edit(row(),String); expect(state.draft.value).toBeNull();
            scope.stop(); resolve(result(operation==='load'?[row()]:{created:1,nextTemplateId:null,invalidPlanIds:[],hasDateBacklog:false})); await work;
            expect(state.items.value).toEqual([]); expect(state.discovery.value).toBeNull();
            await state.load(); await state.saveDraft(Number);
        }
    });
    test('reads, edits one period and confirms only for matching', async () => {
        const state = useScheduleOccurrences(); await state.load(); expect(state.items.value).toHaveLength(1);
        state.edit(row(), amount => String(amount/100)); state.draft.value!.amountText='120.00';
        await state.saveDraft(value => Number(value)*100);
        expect(updateScheduleOccurrence).toHaveBeenCalledWith(1,{expectedVersion:1,amountCents:12000,expectedDate:'2026-10-04',comment:''});
        expect(state.draft.value).toBeNull(); await state.changeStatus(row(),'to_match');
        expect(updateScheduleOccurrence).toHaveBeenLastCalledWith(1,{expectedVersion:1,status:'to_match'});
    });
    test('shows discovery remainder and invalid plans without declaring them complete', async () => {
        discoverScheduleOccurrences.mockResolvedValueOnce(result({created:2,invalidPlanIds:[7],nextTemplateId:100,hasDateBacklog:true}));
        const state=useScheduleOccurrences(); await state.discover(); expect(state.discovery.value?.invalidPlanIds).toEqual([7]);
        await state.discover(); expect(discoverScheduleOccurrences).toHaveBeenLastCalledWith(100);
        expect(state.nextTemplateId.value).toBe(0);
    });
    test('preserves draft on failure, validates cents and rebases only from explicit refresh', async () => {
        const state=useScheduleOccurrences(); await state.load(); state.edit(row(),String);
        await state.saveDraft(()=>NaN); expect(updateScheduleOccurrence).not.toHaveBeenCalled();
        updateScheduleOccurrence.mockRejectedValue(new Error('conflict')); await state.saveDraft(()=>12000);
        expect(state.draft.value).not.toBeNull(); expect(state.error.value).toBeTruthy();
        getScheduleOccurrences.mockResolvedValue(result([row(1,3)])); await state.load();
        expect(state.draft.value?.version).toBe(3);
    });
    test('prevents repeat mutation and ignores disposed requests', async () => {
        const scope=vue.effectScope(); const state=scope.run(()=>useScheduleOccurrences());
        let resolve!:(value:any)=>void; updateScheduleOccurrence.mockImplementation(()=>new Promise(r=>{resolve=r;}));
        const work=state.changeStatus(row(),'skipped'); await state.changeStatus(row(),'skipped');
        expect(updateScheduleOccurrence).toHaveBeenCalledTimes(1); scope.stop(); resolve(result(row())); await work;
        expect(getScheduleOccurrences).not.toHaveBeenCalled();
    });
});
