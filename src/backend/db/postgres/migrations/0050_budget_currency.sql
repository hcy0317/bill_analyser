-- A NULL currency means that the budget has no verified unit. Never backfill from user preferences.
ALTER TABLE budgets
    ADD COLUMN IF NOT EXISTS currency TEXT;

ALTER TABLE budgets ADD CONSTRAINT chk_budgets_currency
    CHECK (currency IS NULL OR currency ~ '^[A-Z]{3}$');

-- Snapshot currency is historical evidence, not the budget's current currency.
ALTER TABLE budget_history ADD COLUMN IF NOT EXISTS currency TEXT;
ALTER TABLE budget_history ADD CONSTRAINT chk_budget_history_currency
    CHECK (currency IS NULL OR currency ~ '^[A-Z]{3}$');
