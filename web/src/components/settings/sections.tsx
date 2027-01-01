// The settings registry, on its own.
//
// It used to live inside a 2,514-line component, which meant the list of
// sections could not be read — let alone tested — without dragging the whole
// modal (every field, every handler, every icon) into the same file. Nothing
// here knows how a section renders; this is the table the modal walks.
import type { ReactNode } from 'react';
import {
  Clock,
  Download,
  External,
  Filter,
  Globe,
  HardDrive,
  Moon,
  Refresh,
  Server,
  Settings as SettingsIcon,
  Sliders,
  Zap,
} from '../Icons';

export type SectionId =
  | 'general'
  | 'appearance'
  | 'downloads'
  | 'speed'
  | 'connection'
  | 'scheduler'
  | 'automation'
  | 'browser'
  | 'data'
  | 'tools'
  | 'about'
  | 'rules'
  | 'watchers';

export interface Section {
  id: SectionId;
  label: string;
  icon: ReactNode;
  title: string;
  subtitle: string;
  keywords: string;
}

export const SECTIONS: Section[] = [
  {
    id: 'general',
    label: 'General',
    icon: <SettingsIcon size={15} />,
    title: 'General',
    subtitle: 'Where files land and how many downloads run at once.',
    keywords: 'folder directory concurrency connections resume launch start',
  },
  {
    id: 'appearance',
    label: 'Appearance',
    icon: <Moon size={15} />,
    title: 'Appearance',
    subtitle: 'Changes apply instantly, everywhere in the window.',
    keywords: 'theme dark light system accent colour color',
  },
  {
    id: 'downloads',
    label: 'Downloads',
    icon: <Download size={15} />,
    title: 'Downloads',
    subtitle: 'What happens when a link is added, and how files are stored.',
    keywords: 'auto sort folders duplicate retries clipboard watch notifications',
  },
  {
    id: 'rules',
    label: 'Rules',
    icon: <Filter size={15} />,
    title: 'Rules',
    subtitle: 'Route downloads by host, name or extension — the first match wins.',
    keywords: 'rules packagizer route host extension folder priority limit pattern automation',
  },
  {
    id: 'watchers',
    label: 'Watchers',
    icon: <Refresh size={15} />,
    title: 'Watchers',
    subtitle: 'Feeds and pages that keep feeding the queue on their own.',
    keywords: 'watch rss feed atom crawler poll auto episode series',
  },
  {
    id: 'speed',
    label: 'Speed & queues',
    icon: <Zap size={15} />,
    title: 'Speed & queues',
    subtitle: 'Keep bandwidth free for calls and games without stopping the queue.',
    keywords: 'limit bandwidth throttle queue concurrent',
  },
  {
    id: 'connection',
    label: 'Connection',
    icon: <Globe size={15} />,
    title: 'Connection',
    subtitle: 'How GetWort talks to the servers it downloads from.',
    keywords: 'proxy user agent network http socks',
  },
  {
    id: 'scheduler',
    label: 'Scheduler',
    icon: <Clock size={15} />,
    title: 'Scheduler',
    subtitle: 'A quieter speed during the hours you choose — in your own timezone.',
    keywords: 'schedule night window time limit',
  },
  {
    id: 'automation',
    label: 'Automation',
    icon: <Refresh size={15} />,
    title: 'Automation',
    subtitle: 'Pipelines, hooks and shutdown when a download finishes.',
    keywords: 'pipeline autopilot studio verify hash rename move extract unzip notify command hook script shutdown power off after queue empty',
  },
  {
    id: 'browser',
    label: 'Browser integration',
    icon: <External size={15} />,
    title: 'Browser integration',
    subtitle: 'Send links straight from Chrome, Edge or Firefox to the engine.',
    keywords: 'extension chrome firefox edge capture port',
  },
  {
    id: 'data',
    label: 'Data',
    icon: <HardDrive size={15} />,
    title: 'Data',
    subtitle: 'Move a download list between machines, or keep a backup.',
    keywords: 'import export json aria2 backup state',
  },
  {
    id: 'tools',
    label: 'Tools',
    icon: <Sliders size={15} />,
    title: 'Tools',
    subtitle: 'Small utilities that save a trip to the terminal.',
    keywords: 'hash checksum md5 sha1 sha256 link check probe cleanup part logs diagnostics',
  },
  {
    id: 'about',
    label: 'About',
    icon: <Server size={15} />,
    title: 'About GetWort',
    subtitle: 'One Rust engine, one React UI, a thin Tauri shell.',
    keywords: 'version system engine data folder uptime',
  },
];
