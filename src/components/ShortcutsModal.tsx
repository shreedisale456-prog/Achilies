interface ShortcutsModalProps {
  open: boolean;
  onClose: () => void;
}

const SHORTCUTS = [
  { keys: "Ctrl + N", desc: "New Chat Session" },
  { keys: "Ctrl + K", desc: "Quick Session Switcher / Search Focus" },
  { keys: "Ctrl + J", desc: "Toggle Raw CLI Terminal Drawer (Hide Keep Warm)" },
  { keys: "Ctrl + \\", desc: "Toggle Right Preview Rail" },
  { keys: "Ctrl + ,", desc: "Open / Toggle Hermes Control Center" },
  { keys: "Esc", desc: "Interrupt Active Streaming Turn (outside PTY)" },
  { keys: "Ctrl + /", desc: "Toggle Keyboard Shortcuts Cheat Sheet" },
];

export function ShortcutsModal({ open, onClose }: ShortcutsModalProps) {
  if (!open) return null;
  return (
    <div className="modal-backdrop" onClick={onClose} data-testid="shortcuts-modal">
      <div className="modal-card" onClick={(e) => e.stopPropagation()}>
        <div className="rail-header">
          <span>KEYBOARD SHORTCUTS</span>
          <button type="button" onClick={onClose}>
            ×
          </button>
        </div>
        <div className="modal-body">
          <table className="cc-table">
            <tbody>
              {SHORTCUTS.map((s) => (
                <tr key={s.keys}>
                  <td>
                    <kbd className="kbd-key">{s.keys}</kbd>
                  </td>
                  <td>{s.desc}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
