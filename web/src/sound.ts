/**
 * Audio cues for the app.
 *
 * Every cue is synthesised with the Web Audio API instead of shipping files:
 * a download manager that adds 200 KB of MP3s for three beeps is a bad trade,
 * and a square/triangle envelope is enough for "did it finish?".
 *
 * Rules:
 * - nothing plays unless `soundEnabled` is on and the volume is above 0;
 * - the per-event switches decide *which* cue is allowed;
 * - the browser/webview needs one gesture before audio may start, so the first
 *   click or key press resumes the context; cues before that are simply skipped.
 */

import type { Settings } from './types';

export type SoundCue = 'complete' | 'error' | 'allDone' | 'add';

interface Note {
  /** Hertz. */
  frequency: number;
  /** Seconds after the cue starts. */
  at: number;
  /** Seconds. */
  length: number;
  type: OscillatorType;
  /** 0-1 before the volume is applied. */
  gain: number;
}

interface CueConfig {
  enabled: boolean;
  pack: string;
  volume: number;
  complete: boolean;
  error: boolean;
  allDone: boolean;
  add: boolean;
}

const DEFAULTS: CueConfig = {
  enabled: true,
  pack: 'chime',
  volume: 55,
  complete: true,
  error: true,
  allDone: true,
  add: false,
};

/** The packs an install can pick from, in menu order. */
export const SOUND_PACKS: { id: string; name: string; hint: string }[] = [
  { id: 'chime', name: 'Chime', hint: 'A bright two-note rise.' },
  { id: 'soft', name: 'Soft', hint: 'Warm triangles, long decay.' },
  { id: 'blip', name: 'Blip', hint: 'One short tick. Barely there.' },
  { id: 'arcade', name: 'Arcade', hint: 'A tiny square-wave arpeggio.' },
];

const PACKS: Record<string, Record<SoundCue, Note[]>> = {
  chime: {
    complete: [
      { frequency: 659.25, at: 0, length: 0.18, type: 'sine', gain: 0.5 },
      { frequency: 987.77, at: 0.11, length: 0.34, type: 'sine', gain: 0.42 },
    ],
    allDone: [
      { frequency: 523.25, at: 0, length: 0.22, type: 'sine', gain: 0.42 },
      { frequency: 659.25, at: 0.1, length: 0.24, type: 'sine', gain: 0.42 },
      { frequency: 783.99, at: 0.2, length: 0.26, type: 'sine', gain: 0.44 },
      { frequency: 1046.5, at: 0.31, length: 0.42, type: 'sine', gain: 0.5 },
    ],
    error: [
      { frequency: 311.13, at: 0, length: 0.2, type: 'triangle', gain: 0.45 },
      { frequency: 233.08, at: 0.15, length: 0.4, type: 'triangle', gain: 0.42 },
    ],
    add: [{ frequency: 880, at: 0, length: 0.08, type: 'sine', gain: 0.3 }],
  },
  soft: {
    complete: [
      { frequency: 523.25, at: 0, length: 0.26, type: 'triangle', gain: 0.36 },
      { frequency: 659.25, at: 0.13, length: 0.4, type: 'triangle', gain: 0.32 },
    ],
    allDone: [
      { frequency: 392, at: 0, length: 0.3, type: 'triangle', gain: 0.32 },
      { frequency: 523.25, at: 0.12, length: 0.34, type: 'triangle', gain: 0.32 },
      { frequency: 659.25, at: 0.24, length: 0.5, type: 'triangle', gain: 0.34 },
    ],
    error: [
      { frequency: 261.63, at: 0, length: 0.3, type: 'triangle', gain: 0.36 },
      { frequency: 196, at: 0.16, length: 0.55, type: 'triangle', gain: 0.34 },
    ],
    add: [{ frequency: 587.33, at: 0, length: 0.1, type: 'triangle', gain: 0.24 }],
  },
  blip: {
    complete: [
      { frequency: 1046.5, at: 0, length: 0.05, type: 'square', gain: 0.16 },
      { frequency: 1318.5, at: 0.06, length: 0.07, type: 'square', gain: 0.14 },
    ],
    allDone: [
      { frequency: 880, at: 0, length: 0.05, type: 'square', gain: 0.14 },
      { frequency: 1108.7, at: 0.06, length: 0.05, type: 'square', gain: 0.14 },
      { frequency: 1318.5, at: 0.12, length: 0.1, type: 'square', gain: 0.16 },
    ],
    error: [
      { frequency: 220, at: 0, length: 0.08, type: 'square', gain: 0.16 },
      { frequency: 164.81, at: 0.09, length: 0.14, type: 'square', gain: 0.16 },
    ],
    add: [{ frequency: 1244.5, at: 0, length: 0.04, type: 'square', gain: 0.12 }],
  },
  arcade: {
    complete: [
      { frequency: 523.25, at: 0, length: 0.07, type: 'square', gain: 0.22 },
      { frequency: 659.25, at: 0.07, length: 0.07, type: 'square', gain: 0.22 },
      { frequency: 783.99, at: 0.14, length: 0.14, type: 'square', gain: 0.22 },
    ],
    allDone: [
      { frequency: 523.25, at: 0, length: 0.07, type: 'square', gain: 0.22 },
      { frequency: 659.25, at: 0.07, length: 0.07, type: 'square', gain: 0.22 },
      { frequency: 783.99, at: 0.14, length: 0.07, type: 'square', gain: 0.22 },
      { frequency: 1046.5, at: 0.21, length: 0.22, type: 'square', gain: 0.24 },
    ],
    error: [
      { frequency: 392, at: 0, length: 0.1, type: 'square', gain: 0.2 },
      { frequency: 311.13, at: 0.1, length: 0.1, type: 'square', gain: 0.2 },
      { frequency: 261.63, at: 0.2, length: 0.22, type: 'square', gain: 0.22 },
    ],
    add: [{ frequency: 783.99, at: 0, length: 0.05, type: 'square', gain: 0.16 }],
  },
};

let config: CueConfig = { ...DEFAULTS };
let context: AudioContext | null = null;

type AudioContextCtor = new () => AudioContext;

function audioContext(): AudioContext | null {
  if (typeof window === 'undefined') return null;
  if (!context) {
    const ctor = (window.AudioContext ??
      (window as unknown as { webkitAudioContext?: AudioContextCtor }).webkitAudioContext) as
      | AudioContextCtor
      | undefined;
    if (!ctor) return null;
    try {
      context = new ctor();
    } catch {
      return null;
    }
  }
  if (context.state === 'suspended') void context.resume().catch(() => undefined);
  return context;
}

// Audio may only start after a gesture; warm the context up on the first one.
if (typeof document !== 'undefined') {
  const unlock = (): void => {
    const ctx = audioContext();
    if (ctx && ctx.state === 'suspended') void ctx.resume().catch(() => undefined);
  };
  document.addEventListener('pointerdown', unlock, { once: true });
  document.addEventListener('keydown', unlock, { once: true });
}

/** Mirror the engine settings into the cue engine; called on every update. */
export function configureSounds(settings: Settings | null): void {
  if (!settings) {
    config = { ...DEFAULTS };
    return;
  }
  config = {
    enabled: settings.soundEnabled ?? DEFAULTS.enabled,
    pack: settings.soundPack ?? DEFAULTS.pack,
    volume: settings.soundVolume ?? DEFAULTS.volume,
    complete: settings.soundOnComplete ?? DEFAULTS.complete,
    error: settings.soundOnError ?? DEFAULTS.error,
    allDone: settings.soundOnAllDone ?? DEFAULTS.allDone,
    add: settings.soundOnAdd ?? DEFAULTS.add,
  };
}

function allowed(cue: SoundCue): boolean {
  switch (cue) {
    case 'complete':
      return config.complete;
    case 'error':
      return config.error;
    case 'allDone':
      return config.allDone;
    case 'add':
      return config.add;
    default:
      return false;
  }
}

function render(cue: SoundCue, pack: string, volume: number): void {
  if (volume <= 0) return;
  const notes = (PACKS[pack] ?? PACKS.chime!)[cue];
  if (!notes || notes.length === 0) return;
  const ctx = audioContext();
  if (!ctx) return;

  const master = ctx.createGain();
  // Cues sit under the OS notification, not on top of it: 0-100 maps to 0-0.5.
  master.gain.value = Math.min(1, volume / 100) * 0.5;
  master.connect(ctx.destination);

  const start = ctx.currentTime + 0.01;
  for (const note of notes) {
    const oscillator = ctx.createOscillator();
    const envelope = ctx.createGain();
    oscillator.type = note.type;
    oscillator.frequency.setValueAtTime(note.frequency, start + note.at);

    const from = start + note.at;
    envelope.gain.setValueAtTime(0.0001, from);
    envelope.gain.exponentialRampToValueAtTime(Math.max(0.0002, note.gain), from + 0.012);
    envelope.gain.exponentialRampToValueAtTime(0.0001, from + note.length);

    oscillator.connect(envelope);
    envelope.connect(master);
    oscillator.start(from);
    oscillator.stop(from + note.length + 0.02);
  }

  // Let the graph disappear once the tail has played.
  const tail = notes.reduce((end, note) => Math.max(end, note.at + note.length), 0);
  window.setTimeout(() => master.disconnect(), (tail + 0.5) * 1000);
}

/** Play a cue if the settings allow it. Never throws, never blocks. */
export function playCue(cue: SoundCue): void {
  if (!config.enabled || !allowed(cue)) return;
  render(cue, config.pack, config.volume);
}

/** Play a cue regardless of the switches — used by the Settings preview. */
export function previewCue(cue: SoundCue, pack = config.pack, volume = config.volume): void {
  render(cue, pack, volume);
}
