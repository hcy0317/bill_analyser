import { isApiConflict } from './http.ts';

export type CategoryRuleVersion = number;

export interface CategoryRuleItem {
    id: number;
    version?: CategoryRuleVersion;
    name: string;
    category_id: number | null;
    category_name: string | null;
    sub_category_name: string | null;
    priority: number;
    rule_expression: string;
    regex_enabled: boolean;
    enabled: boolean;
    applied_count: number;
}

export interface CategoryRulePayload {
    category_id: number;
    name: string;
    priority: number;
    rule_expression: string;
    regex_enabled: boolean;
    enabled: boolean;
}

export type VersionedCategoryRulePatch = Partial<CategoryRulePayload> & {
    expected_version: CategoryRuleVersion;
};

export function isCategoryRuleVersion(value: unknown): value is CategoryRuleVersion {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

/** 只提交相对编辑起点的差量；缺少可信版本或没有变化时不写入。 */
export function buildVersionedCategoryRulePatch(
    version: unknown,
    edited: Partial<CategoryRulePayload>,
    compared?: Partial<CategoryRulePayload>
): VersionedCategoryRulePatch | null {
    if (!isCategoryRuleVersion(version)) {
        return null;
    }

    const patch: VersionedCategoryRulePatch = { expected_version: version };
    const fields = ['category_id', 'name', 'priority', 'rule_expression', 'regex_enabled', 'enabled'] as const;
    let changed = false;
    for (const field of fields) {
        const value = edited[field];
        if (value !== undefined && value !== compared?.[field]) {
            Object.assign(patch, { [field]: value });
            changed = true;
        }
    }
    return changed ? patch : null;
}

export function isCategoryRuleVersionConflict(error: unknown): boolean {
    return isApiConflict(error, 'CATEGORY_RULE_VERSION_CONFLICT');
}
