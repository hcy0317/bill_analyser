export interface ImportRecoverySlot {
    session_id: string;
    session_version: number;
    status: string;
    updated_at: string;
    file_count: number;
    parsed_count: number;
    preview_count: number;
    preview_revision: string;
    selected_count: number;
    protected: boolean;
}

export interface ImportRecoveryCreationPlan {
    sessions: ImportRecoverySlot[];
    evict_session_ids: string[];
}
