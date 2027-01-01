import { useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { CornerDownLeft, Search } from './Icons';
import { useDialogFocus } from '../dialog';

export interface Command {
  id: string;
  label: string;
  group: string;
  hint?: string;
  icon?: ReactNode;
  keywords?: string;
  run: () => void;
}

interface Props {
  commands: Command[];
  onClose: () => void;
}

export function CommandPalette({ commands, onClose }: Props) {
  const [query, setQuery] = useState('');
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  // The palette says `aria-modal="true"`, so it has to behave like one: Tab stays inside, Escape
  // closes it, and the focus goes back to whatever opened it. It used to take the focus and keep
  // none of those promises — Tab walked out of it and nothing came back.
  useDialogFocus({ ref: rootRef, onClose: () => onCloseRef.current() });

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const list = needle
      ? commands.filter((command) =>
          `${command.label} ${command.group} ${command.keywords ?? ''}`.toLowerCase().includes(needle),
        )
      : commands;
    return list.slice(0, 40);
  }, [commands, query]);

  useEffect(() => {
    setIndex(0);
  }, [query]);

  useEffect(() => {
    const active = listRef.current?.querySelector('.palette-item.active');
    active?.scrollIntoView({ block: 'nearest' });
  }, [index]);

  const run = (command: Command | undefined) => {
    if (!command) return;
    onClose();
    // Let the dialog unmount before the action opens another one.
    window.setTimeout(() => command.run(), 0);
  };

  return (
    <div className="palette-host" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className="palette" role="dialog" aria-modal="true" aria-label="Command palette" ref={rootRef}>
        <div className="palette-search">
          <Search size={16} />
          <input
            ref={inputRef}
            data-autofocus
            value={query}
            placeholder="Type a command, a filter or a file name…"
            aria-label="Command palette search"
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown') {
                event.preventDefault();
                setIndex((current) => Math.min(filtered.length - 1, current + 1));
              } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                setIndex((current) => Math.max(0, current - 1));
              } else if (event.key === 'Enter') {
                event.preventDefault();
                run(filtered[index]);
              }
            }}
          />
          <kbd>Esc</kbd>
        </div>

        <div className="palette-list" ref={listRef} role="listbox">
          {filtered.length === 0 ? (
            <p className="palette-empty">Nothing matches “{query}”.</p>
          ) : (
            filtered.map((command, position) => {
              const previous = filtered[position - 1];
              const showGroup = !previous || previous.group !== command.group;
              return (
                <div key={command.id}>
                  {showGroup ? <div className="palette-group">{command.group}</div> : null}
                  <button
                    className={`palette-item${position === index ? ' active' : ''}`}
                    onMouseEnter={() => setIndex(position)}
                    onClick={() => run(command)}
                    type="button"
                    role="option"
                    aria-selected={position === index}
                  >
                    <span className="palette-icon">{command.icon}</span>
                    <span className="palette-label">{command.label}</span>
                    {command.hint ? <span className="palette-hint">{command.hint}</span> : null}
                  </button>
                </div>
              );
            })
          )}
        </div>

        <div className="palette-foot">
          <span>
            <kbd>↑</kbd>
            <kbd>↓</kbd> move
          </span>
          <span>
            <CornerDownLeft size={12} /> run
          </span>
          <span>
            <kbd>Ctrl</kbd> <kbd>K</kbd> anywhere
          </span>
        </div>
      </div>
    </div>
  );
}
