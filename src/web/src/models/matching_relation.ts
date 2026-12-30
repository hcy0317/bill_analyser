export interface MatchingPairState {
    version?: number;
    relation?: Record<string, unknown> | null;
}

export interface MatchingPairExpectedState {
    expectedPairVersion: number;
    expectedGroupVersion?: number;
}

function isVersion(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

export function normalizeMatchingPairState(raw: Record<string, unknown>): MatchingPairState {
    return {
        version: isVersion(raw['version']) ? raw['version'] : undefined,
        // An invalid relation must not become a legacy (unmapped) pair.
        relation: raw['relation'] == null ? null :
            typeof raw['relation'] === 'object' && !Array.isArray(raw['relation']) ? raw['relation'] as Record<string, unknown> : {}
    };
}

export function matchingPairExpectedState(pair: MatchingPairState): MatchingPairExpectedState | null {
    if (!isVersion(pair.version)) return null;
    const relation = pair.relation;
    if (relation == null) return { expectedPairVersion: pair.version };
    if (relation['schemaVersion'] !== 1 || !['one_to_one', 'legacy_evidence'].includes(String(relation['kind'])) ||
        relation['status'] !== 'accepted' || !isVersion(relation['groupVersion'])) return null;
    return { expectedPairVersion: pair.version, expectedGroupVersion: relation['groupVersion'] };
}
