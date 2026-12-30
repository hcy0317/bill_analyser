import { expect, test } from '@jest/globals';
import { normalizeMatchingPairState, matchingPairExpectedState } from '@/models/matching_relation.ts';

test('pair snapshots retain versions and refuse unknown relation formats', () => {
    const relation = { schemaVersion: 1, kind: 'one_to_one', groupVersion: 3, groupId: 7, status: 'accepted', stale: false, members: [] };
    expect(matchingPairExpectedState(normalizeMatchingPairState({ version: 2, relation }))).toEqual({ expectedPairVersion: 2, expectedGroupVersion: 3 });
    expect(matchingPairExpectedState(normalizeMatchingPairState({ version: 2 }))).toEqual({ expectedPairVersion: 2 });
    for (const invalid of [0, -1, 1.5, '2', undefined, Number.MAX_SAFE_INTEGER + 1]) {
        expect(matchingPairExpectedState(normalizeMatchingPairState({ version: invalid }))).toBeNull();
    }
    for (const invalid of [{}, { ...relation, schemaVersion: 2 }, { ...relation, kind: 'multi_leg' }, { ...relation, groupVersion: 0 }, { ...relation, status: 'rejected' }]) {
        expect(matchingPairExpectedState(normalizeMatchingPairState({ version: 2, relation: invalid }))).toBeNull();
    }
    expect(matchingPairExpectedState(normalizeMatchingPairState({ version: 2, relation: { ...relation, kind: 'legacy_evidence', stale: true } }))).toEqual({ expectedPairVersion: 2, expectedGroupVersion: 3 });
});
