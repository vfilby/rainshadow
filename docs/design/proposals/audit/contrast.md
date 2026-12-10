# Contrast, measured from app.css (WCAG 2.2: 4.5:1 text, 3:1 non-text)

## dark

| where | fg | bg | ratio | need | |
|---|---|---|---|---|---|
| body text on chat | `--fg` | `--bg-chat` | 15.12 | 4.5 | pass |
| dim text (topic, sidebar rows) on chat | `--fg-dim` | `--bg-chat` | 6.62 | 4.5 | pass |
| dim text on sidebar | `--fg-dim` | `--bg-sidebar` | 6.72 | 4.5 | pass |
| faint text (timestamps, 11px) on chat | `--fg-faint` | `--bg-chat` | 3.63 | 4.5 | **FAIL** |
| faint text (section labels, 10.5px) on sidebar | `--fg-faint` | `--bg-sidebar` | 3.69 | 4.5 | **FAIL** |
| faint text (⌘K box, placeholders) on sunk | `--fg-faint` | `--bg-sunk` | 3.74 | 4.5 | **FAIL** |
| faint text on raised (dialog 'or type …') | `--fg-faint` | `--bg-raised` | 3.21 | 4.5 | **FAIL** |
| faint text on hovered line | `--fg-faint` | `--bg-hover` | 3.01 | 4.5 | **FAIL** |
| dim text on active sidebar row / unread badge | `--fg-dim` | `--bg-active` | 4.83 | 4.5 | pass |
| accent link (thread link, 12px) on chat | `--accent` | `--bg-chat` | 7.38 | 4.5 | pass |
| primary button text (accent-fg on accent) | `--accent-fg` | `--accent` | 7.38 | 4.5 | pass |
| mention badge (ink on mention) | `--ink` | `--mention` | 9.59 | 4.5 | pass |
| danger text on chat ('new messages', errors) | `--danger` | `--bg-chat` | 6.32 | 4.5 | pass |
| danger text on raised (dialog errors) | `--danger` | `--bg-raised` | 5.59 | 4.5 | pass |
| danger on danger-soft (buffer error banner) | `--danger` | `--danger-soft/bg-chat` | 5.32 | 4.5 | pass |
| fg-strong on warn-soft (offline banner) | `--fg-strong` | `--warn-soft/bg` | 13.67 | 4.5 | pass |
| text on mention-soft line | `--fg` | `--mention-soft/bg-chat` | 12.48 | 4.5 | pass |
| ok dot, non-text, on sidebar | `--ok` | `--bg-sidebar` | 9.74 | 3 | pass |
| input border, non-text, on sunk | `--border-strong` | `--bg-sunk` | 1.85 | 3 | **FAIL** |
| input/card border, non-text, on raised | `--border-strong` | `--bg-raised` | 1.59 | 3 | **FAIL** |
| reaction chip border, non-text, on chat | `--border-strong` | `--bg-chat` | 1.79 | 3 | **FAIL** |
| focus ring (accent), non-text, on chat | `--accent` | `--bg-chat` | 7.38 | 3 | pass |
| focus ring (accent), non-text, on sidebar | `--accent` | `--bg-sidebar` | 7.50 | 3 | pass |
| mention bar, non-text, on mention-soft | `--mention` | `--mention-soft/bg-chat` | 7.47 | 3 | pass |
| nick-0 (13px bold) on chat | `--nick-0` | `--bg-chat` | 10.85 | 4.5 | pass |
| nick-1 (13px bold) on chat | `--nick-1` | `--bg-chat` | 10.06 | 4.5 | pass |
| nick-2 (13px bold) on chat | `--nick-2` | `--bg-chat` | 12.13 | 4.5 | pass |
| nick-3 (13px bold) on chat | `--nick-3` | `--bg-chat` | 7.84 | 4.5 | pass |
| nick-4 (13px bold) on chat | `--nick-4` | `--bg-chat` | 8.07 | 4.5 | pass |
| nick-5 (13px bold) on chat | `--nick-5` | `--bg-chat` | 12.69 | 4.5 | pass |
| nick-6 (13px bold) on chat | `--nick-6` | `--bg-chat` | 14.49 | 4.5 | pass |
| nick-7 (13px bold) on chat | `--nick-7` | `--bg-chat` | 9.15 | 4.5 | pass |
| nick-8 (13px bold) on chat | `--nick-8` | `--bg-chat` | 10.18 | 4.5 | pass |
| nick-9 (13px bold) on chat | `--nick-9` | `--bg-chat` | 13.91 | 4.5 | pass |
| nick-10 (13px bold) on chat | `--nick-10` | `--bg-chat` | 9.17 | 4.5 | pass |
| nick-11 (13px bold) on chat | `--nick-11` | `--bg-chat` | 8.35 | 4.5 | pass |

## light

| where | fg | bg | ratio | need | |
|---|---|---|---|---|---|
| body text on chat | `--fg` | `--bg-chat` | 16.53 | 4.5 | pass |
| dim text (topic, sidebar rows) on chat | `--fg-dim` | `--bg-chat` | 5.82 | 4.5 | pass |
| dim text on sidebar | `--fg-dim` | `--bg-sidebar` | 4.78 | 4.5 | pass |
| faint text (timestamps, 11px) on chat | `--fg-faint` | `--bg-chat` | 3.12 | 4.5 | **FAIL** |
| faint text (section labels, 10.5px) on sidebar | `--fg-faint` | `--bg-sidebar` | 2.56 | 4.5 | **FAIL** |
| faint text (⌘K box, placeholders) on sunk | `--fg-faint` | `--bg-sunk` | 2.66 | 4.5 | **FAIL** |
| faint text on raised (dialog 'or type …') | `--fg-faint` | `--bg-raised` | 3.32 | 4.5 | **FAIL** |
| faint text on hovered line | `--fg-faint` | `--bg-hover` | 2.35 | 4.5 | **FAIL** |
| dim text on active sidebar row / unread badge | `--fg-dim` | `--bg-active` | 3.90 | 4.5 | **FAIL** |
| accent link (thread link, 12px) on chat | `--accent` | `--bg-chat` | 7.20 | 4.5 | pass |
| primary button text (accent-fg on accent) | `--accent-fg` | `--accent` | 7.65 | 4.5 | pass |
| mention badge (ink on mention) | `--ink` | `--mention` | 3.76 | 4.5 | **FAIL** |
| danger text on chat ('new messages', errors) | `--danger` | `--bg-chat` | 6.15 | 4.5 | pass |
| danger text on raised (dialog errors) | `--danger` | `--bg-raised` | 6.54 | 4.5 | pass |
| danger on danger-soft (buffer error banner) | `--danger` | `--danger-soft/bg-chat` | 5.24 | 4.5 | pass |
| fg-strong on warn-soft (offline banner) | `--fg-strong` | `--warn-soft/bg` | 15.38 | 4.5 | pass |
| text on mention-soft line | `--fg` | `--mention-soft/bg-chat` | 14.59 | 4.5 | pass |
| ok dot, non-text, on sidebar | `--ok` | `--bg-sidebar` | 3.90 | 3 | pass |
| input border, non-text, on sunk | `--border-strong` | `--bg-sunk` | 1.53 | 3 | **FAIL** |
| input/card border, non-text, on raised | `--border-strong` | `--bg-raised` | 1.92 | 3 | **FAIL** |
| reaction chip border, non-text, on chat | `--border-strong` | `--bg-chat` | 1.80 | 3 | **FAIL** |
| focus ring (accent), non-text, on chat | `--accent` | `--bg-chat` | 7.20 | 3 | pass |
| focus ring (accent), non-text, on sidebar | `--accent` | `--bg-sidebar` | 5.91 | 3 | pass |
| mention bar, non-text, on mention-soft | `--mention` | `--mention-soft/bg-chat` | 4.43 | 3 | pass |
| nick-0 (13px bold) on chat | `--nick-0` | `--bg-chat` | 4.46 | 4.5 | **FAIL** |
| nick-1 (13px bold) on chat | `--nick-1` | `--bg-chat` | 4.80 | 4.5 | pass |
| nick-2 (13px bold) on chat | `--nick-2` | `--bg-chat` | 4.63 | 4.5 | pass |
| nick-3 (13px bold) on chat | `--nick-3` | `--bg-chat` | 5.44 | 4.5 | pass |
| nick-4 (13px bold) on chat | `--nick-4` | `--bg-chat` | 5.06 | 4.5 | pass |
| nick-5 (13px bold) on chat | `--nick-5` | `--bg-chat` | 4.05 | 4.5 | **FAIL** |
| nick-6 (13px bold) on chat | `--nick-6` | `--bg-chat` | 4.24 | 4.5 | **FAIL** |
| nick-7 (13px bold) on chat | `--nick-7` | `--bg-chat` | 5.73 | 4.5 | pass |
| nick-8 (13px bold) on chat | `--nick-8` | `--bg-chat` | 5.06 | 4.5 | pass |
| nick-9 (13px bold) on chat | `--nick-9` | `--bg-chat` | 4.41 | 4.5 | **FAIL** |
| nick-10 (13px bold) on chat | `--nick-10` | `--bg-chat` | 4.50 | 4.5 | pass |
| nick-11 (13px bold) on chat | `--nick-11` | `--bg-chat` | 6.21 | 4.5 | pass |

Failures: dark 8, light 14 of 36 pairs each.
