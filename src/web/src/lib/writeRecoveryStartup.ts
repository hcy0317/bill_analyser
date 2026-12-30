import { listUnknownWrites, reconcileWriteOperations, type WriteRecoveryReconcileResult } from './writeRecovery.ts';

export async function reconcileUnknownWritesOnStartup(): Promise<WriteRecoveryReconcileResult | null> {
    if (listUnknownWrites().length === 0) {
        return null;
    }
    try {
        const { default: services } = await import('./services.ts');
        return await reconcileWriteOperations(services, { includeServerPending: false });
    } catch {
        return null;
    }
}
