import type { ImportRecoveryCreationPlan, ImportRecoverySlot } from '@/models/import_recovery.ts';

// The caller owns its native dialog. Declining produces no create/cancel request;
// the accepted ordered snapshot is sent unchanged for the server's atomic recheck.
export async function prepareImportRecoveryConsent(
    load: () => Promise<ImportRecoveryCreationPlan>,
    confirm: (targets: ImportRecoverySlot[]) => Promise<boolean>
): Promise<ImportRecoveryCreationPlan | null> {
    const plan = await load();
    const targets = plan.evict_session_ids.map(id => {
        const slot = plan.sessions.find(item => item.session_id === id);
        if (!slot || slot.protected) {
            throw new Error('An import is still processing or its state is unknown. Resume or explicitly cancel it before starting another import.');
        }
        return slot;
    });
    if (targets.length && !await confirm(targets)) return null;
    return plan;
}
