import { describe, expect, jest, test } from '@jest/globals';
import ConfirmDialog from '@/components/desktop/ConfirmDialog.vue';
import { mountWithHostRenderer, type HostNode } from '../../helpers/hostRenderer';

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({ tt: (key: string) => key, tm: (key: string) => key })
}));

interface PublicDialog {
    open(text: string): Promise<boolean>;
}

const { h, nextTick } = jest.requireActual('vue') as {
    h(component: unknown, props: Record<string, unknown>): unknown;
    nextTick(): Promise<void>;
};

function textOf(node: HostNode): string {
    return node.text + node.children.map(textOf).join('');
}

function findListener(node: HostNode, event: string, label?: string): ((value?: unknown) => void) | undefined {
    const handler = node.props[event];
    if (typeof handler === 'function' && (label === undefined || textOf(node) === label)) {
        return handler as (value?: unknown) => void;
    }
    for (const child of node.children) {
        const match = findListener(child, event, label);
        if (match) return match;
    }
    return undefined;
}

function mountDialog() {
    let dialog!: PublicDialog;
    const visibility = jest.fn();
    const { app, root } = mountWithHostRenderer({
        render: () => h(ConfirmDialog, {
            ref: (value: PublicDialog) => { dialog = value; },
            'onUpdate:show': visibility
        })
    }, {}, ['VDialog', 'VCard', 'VToolbar', 'VToolbarTitle', 'VCardText', 'VCardActions', 'VSpacer', 'VBtn']);
    return {
        open: (text: string) => dialog.open(text),
        visibility,
        unmount: () => app.unmount(),
        trigger(event: string, value?: unknown, label?: string) {
            const listener = findListener(root, event, label);
            if (!listener) throw new Error(`Missing ${event} listener for ${label ?? 'dialog'}`);
            listener(value);
        }
    };
}

// A lost resolver should fail promptly rather than consume the suite-wide five-minute timeout.
jest.setTimeout(3000);

describe('ConfirmDialog public open and rendered close actions', () => {
    test.each([['OK', true], ['Cancel', false]] as const)('%s settles the pending request as %s', async (label, expected) => {
        const dialog = mountDialog();
        const pending = dialog.open('Delete?');
        await nextTick();
        dialog.trigger('onClick', undefined, label);
        await expect(pending).resolves.toBe(expected);
        dialog.trigger('onUpdate:modelValue', false);
        dialog.unmount();
        expect(dialog.visibility.mock.calls).toEqual([[true], [false]]);
    });

    test('an external close cancels, even when repeated', async () => {
        const dialog = mountDialog();
        const pending = dialog.open('Delete?');
        await nextTick();
        dialog.trigger('onUpdate:modelValue', true);
        expect(dialog.visibility.mock.calls).toEqual([[true]]);
        dialog.trigger('onUpdate:modelValue', false);
        dialog.trigger('onUpdate:modelValue', false);
        await expect(pending).resolves.toBe(false);
        dialog.unmount();
        expect(dialog.visibility.mock.calls).toEqual([[true], [false]]);
    });

    test('reopening cancels the first request and leaves the new request for the user', async () => {
        const dialog = mountDialog();
        const first = dialog.open('First?');
        const second = dialog.open('Second?');
        await expect(first).resolves.toBe(false);
        expect(dialog.visibility.mock.calls).toEqual([[true]]);
        dialog.trigger('onClick', undefined, 'OK');
        await expect(second).resolves.toBe(true);
        dialog.unmount();
    });

    test('Backspace cancels without confirming', async () => {
        const dialog = mountDialog();
        const pending = dialog.open('Delete?');
        await nextTick();
        dialog.trigger('onKeydown', { key: 'Backspace', preventDefault: jest.fn() });
        await expect(pending).resolves.toBe(false);
        dialog.unmount();
    });

    test('unmount cancels a pending request but emits nothing for an idle dialog', async () => {
        const idle = mountDialog();
        idle.unmount();
        expect(idle.visibility).not.toHaveBeenCalled();

        const dialog = mountDialog();
        const pending = dialog.open('Delete?');
        dialog.unmount();
        await expect(pending).resolves.toBe(false);
        expect(dialog.visibility.mock.calls).toEqual([[true], [false]]);
    });
});
