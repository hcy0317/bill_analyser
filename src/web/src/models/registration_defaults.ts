export interface RegistrationPresetRule {
    name: string;
    expression: string;
    priority: number;
}
export interface RegistrationPresetItem {
    name: string;
    icon: string;
    color: string;
    rules: RegistrationPresetRule[];
}
export interface RegistrationPresetCategory extends RegistrationPresetItem {
    type: number;
    subCategories: RegistrationPresetItem[];
}
export interface RegistrationDefaults {
    version: 'standard_daily_v1';
    baseAccounts: RegistrationPresetItem[];
    accounts: RegistrationPresetItem[];
    categories: RegistrationPresetCategory[];
}
