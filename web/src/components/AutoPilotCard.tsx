import { useCallback, useEffect, useMemo, useState } from 'react';
import { api } from '../api';
import { pushToast, useApp } from '../store';
import type { Pipeline, PipelineStep, PipelineTemplate, PilotRun } from '../types';
import { Play, Plus, Trash, Zap } from './Icons';

const STEP_KINDS: { kind: PipelineStep['kind']; label: string; hint: string }[] = [
  { kind: 'verify', label: 'Verify', hint: 'SHA-256 of the file, compared with the checksum when known' },
  { kind: 'rename', label: 'Rename', hint: 'Prefix the file name with this text' },
  { kind: 'move', label: 'Move', hint: 'Folder to move it into (created if missing)' },
  { kind: 'extract', label: 'Extract', hint: 'Unpack a zip/tar next to the file' },
  { kind: 'notify', label: 'Notify', hint: 'Toast in the app (this text, or the file name)' },
  { kind: 'command', label: 'Command', hint: 'Program + arguments (never a shell); runs only after you approve it' },
];

const newId = () => `pl-${Math.random().toString(36).slice(2, 8)}`;

/**
 * AutoPilot Studio: the pipelines that fire when a file finishes.
 *
 * A pipeline is a match (extension, host, size) plus a short list of steps, and
 * it is stored in the settings blob, so the engine sees the change on the next
 * finish without a restart. Runs are read from `/api/pipelines/runs`.
 */
export function AutoPilotCard() {
  const { settings } = useApp();
  const [templates, setTemplates] = useState<PipelineTemplate[]>([]);
  const [runs, setRuns] = useState<PilotRun[]>([]);
  const [busy, setBusy] = useState<string | null>(null);

  const pipelines = useMemo<Pipeline[]>(() => settings?.pipelines ?? [], [settings?.pipelines]);

  const load = useCallback(async () => {
    try {
      const [report, feed] = await Promise.all([api.pipelines(), api.pipelineRuns()]);
      setTemplates(report.templates);
      setRuns(feed.runs);
    } catch {
      /* the engine banner already reports a dead engine */
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 8_000);
    return () => window.clearInterval(timer);
  }, [load]);

  const save = async (next: Pipeline[], message?: string) => {
    try {
      await api.savePipelines(next);
      if (message) pushToast(message, 'success');
    } catch (error) {
      pushToast((error as Error).message, 'error');
    }
  };

  const patchPipeline = (id: string, patch: Partial<Pipeline>) => {
    void save(pipelines.map((pipeline) => (pipeline.id === id ? { ...pipeline, ...patch } : pipeline)));
  };

  const addFromTemplate = (template: PipelineTemplate) => {
    const pipeline: Pipeline = {
      id: newId(),
      name: template.name,
      enabled: true,
      extensions: template.extensions ?? [],
      hosts: [],
      minSize: 0,
      steps: template.steps.map((step) => ({ ...step })),
    };
    void save([...pipelines, pipeline], `“${template.name}” added`);
  };

  const addBlank = () => {
    const pipeline: Pipeline = {
      id: newId(),
      name: 'New pipeline',
      enabled: false,
      extensions: [],
      hosts: [],
      minSize: 0,
      steps: [{ kind: 'verify', value: '' }],
    };
    void save([...pipelines, pipeline]);
  };

  const runNow = async (pipeline: Pipeline) => {
    setBusy(pipeline.id);
    try {
      const run = await api.runPipeline(pipeline.id);
      setRuns((current) => [run, ...current].slice(0, 40));
      pushToast(
        run.outcome === 'ok' ? `${pipeline.name}: done` : `${pipeline.name}: ${run.outcome}`,
        run.outcome === 'ok' ? 'success' : 'error',
      );
    } catch (error) {
      pushToast((error as Error).message, 'error');
    } finally {
      setBusy(null);
    }
  };

  const stepPatch = (pipeline: Pipeline, index: number, patch: Partial<PipelineStep>) => {
    const steps = pipeline.steps.map((step, at) => (at === index ? { ...step, ...patch } : step));
    patchPipeline(pipeline.id, { steps });
  };

  return (
    <>
      <div className="settings-card">
        <div className="card-title">
          <Zap size={14} /> AutoPilot pipelines
        </div>
        <div className="card-note">
          Three things happen in order when a download finishes: File DNA records it, the command hook runs, and every
          enabled pipeline whose match accepts the file runs its steps. A failing step is logged and the rest still run.
        </div>

        {pipelines.length === 0 ? (
          <div className="autopilot-empty">
            No pipeline yet. Start from a template:
            <div className="template-row">
              {templates.map((template) => (
                <button
                  key={template.id}
                  type="button"
                  className="template-chip"
                  title={template.description}
                  onClick={() => addFromTemplate(template)}
                >
                  <Plus size={12} /> {template.name}
                </button>
              ))}
              <button type="button" className="btn btn-ghost btn-tiny" onClick={addBlank}>
                Blank pipeline
              </button>
            </div>
          </div>
        ) : (
          <div className="pipeline-list">
            {pipelines.map((pipeline) => (
              <div className={`pipeline-card${pipeline.enabled ? ' on' : ''}`} key={pipeline.id}>
                <div className="pipeline-head">
                  <input
                    className="input pipeline-name"
                    value={pipeline.name}
                    aria-label="Pipeline name"
                    onChange={(event) => patchPipeline(pipeline.id, { name: event.target.value })}
                  />
                  <button
                    type="button"
                    className="btn btn-ghost btn-tiny"
                    disabled={busy === pipeline.id}
                    onClick={() => void runNow(pipeline)}
                    title="Run it on the most recent finished file"
                  >
                    <Play size={12} /> {busy === pipeline.id ? 'Running…' : 'Run now'}
                  </button>
                  <button
                    type="button"
                    className="icon-btn"
                    title="Delete this pipeline"
                    onClick={() => void save(pipelines.filter((item) => item.id !== pipeline.id), 'Pipeline deleted')}
                  >
                    <Trash size={13} />
                  </button>
                </div>

                <label className="pipeline-toggle">
                  <input
                    type="checkbox"
                    checked={pipeline.enabled}
                    onChange={(event) => patchPipeline(pipeline.id, { enabled: event.target.checked })}
                  />
                  Runs automatically on matching downloads
                </label>

                <div className="pipeline-match-label">
                  <span>Extensions</span>
                  <span>Hosts</span>
                  <span>Min bytes</span>
                </div>
                <div className="pipeline-match">
                  <input
                    className="input mono"
                    value={pipeline.extensions.join(', ')}
                    placeholder="extensions, e.g. iso, mkv (empty = any)"
                    aria-label="Extensions"
                    onChange={(event) =>
                      patchPipeline(pipeline.id, {
                        extensions: event.target.value
                          .split(',')
                          .map((item) => item.trim())
                          .filter(Boolean),
                      })
                    }
                  />
                  <input
                    className="input mono"
                    value={pipeline.hosts.join(', ')}
                    placeholder="hosts, e.g. cdn.example (empty = any)"
                    aria-label="Hosts"
                    onChange={(event) =>
                      patchPipeline(pipeline.id, {
                        hosts: event.target.value
                          .split(',')
                          .map((item) => item.trim())
                          .filter(Boolean),
                      })
                    }
                  />
                  <input
                    className="input mono"
                    type="number"
                    min={0}
                    value={pipeline.minSize}
                    aria-label="Minimum size in bytes"
                    onChange={(event) =>
                      patchPipeline(pipeline.id, { minSize: Math.max(0, Number(event.target.value) || 0) })
                    }
                  />
                </div>

                <ol className="pipeline-steps">
                  {pipeline.steps.map((step, index) => (
                    <li key={index}>
                      <select
                        className="input pipeline-kind"
                        value={step.kind}
                        aria-label={`Step ${index + 1} kind`}
                        onChange={(event) =>
                          stepPatch(pipeline, index, { kind: event.target.value as PipelineStep['kind'] })
                        }
                      >
                        {STEP_KINDS.map((entry) => (
                          <option key={entry.kind} value={entry.kind}>
                            {entry.label}
                          </option>
                        ))}
                      </select>
                      <input
                        className="input mono pipeline-value"
                        value={step.value}
                        placeholder={STEP_KINDS.find((entry) => entry.kind === step.kind)?.hint ?? ''}
                        aria-label={`Step ${index + 1} value`}
                        onChange={(event) => stepPatch(pipeline, index, { value: event.target.value })}
                      />
                      <button
                        type="button"
                        className="icon-btn"
                        title="Remove this step"
                        onClick={() =>
                          patchPipeline(pipeline.id, { steps: pipeline.steps.filter((_, at) => at !== index) })
                        }
                      >
                        <Trash size={12} />
                      </button>
                    </li>
                  ))}
                </ol>
                <button
                  type="button"
                  className="btn btn-ghost btn-tiny"
                  onClick={() =>
                    patchPipeline(pipeline.id, { steps: [...pipeline.steps, { kind: 'notify', value: '' }] })
                  }
                >
                  <Plus size={12} /> Add step
                </button>
              </div>
            ))}
            <div className="template-row">
              {templates
                .filter((template) => !pipelines.some((pipeline) => pipeline.name === template.name))
                .map((template) => (
                  <button
                    key={template.id}
                    type="button"
                    className="template-chip"
                    title={template.description}
                    onClick={() => addFromTemplate(template)}
                  >
                    <Plus size={12} /> {template.name}
                  </button>
                ))}
              <button type="button" className="btn btn-ghost btn-tiny" onClick={addBlank}>
                Blank pipeline
              </button>
            </div>
          </div>
        )}
      </div>

      <div className="settings-card">
        <div className="card-title">Recent runs</div>
        {runs.length === 0 ? (
          <div className="hint-text">Nothing has run yet. “Run now” tries a pipeline on the newest finished file.</div>
        ) : (
          <ul className="run-list">
            {runs.slice(0, 8).map((run, index) => (
              <li key={`${run.at}-${index}`} className={run.outcome}>
                <div className="run-head">
                  <b>{run.pipelineName}</b>
                  <span className="hint-text">
                    {run.fileName} · {run.outcome}
                  </span>
                </div>
                <ul className="run-lines">
                  {run.lines.map((line, at) => (
                    <li key={at}>{line}</li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        )}
      </div>
    </>
  );
}
