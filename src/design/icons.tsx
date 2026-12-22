// Phosphor is the only icon source (regular weight). Decorative unless labelled.
import type { ComponentType } from 'react';
import {
  ArrowLeft, ArrowRight, ArrowUp, ArrowsClockwise, CaretDown, CaretRight, ChatCircle, Check, Compass, Copy, DotsThree, File, Folder, Gear, Info,
  MagnifyingGlass, Paperclip, Plus, Shield, SidebarSimple, Stop, Terminal, Ticket, Warning, X,
  type IconProps,
} from '@phosphor-icons/react';

const icons = {
  plus: Plus,
  search: MagnifyingGlass,
  up: ArrowUp,
  chevron: CaretRight,
  chevronDown: CaretDown,
  terminal: Terminal,
  file: File,
  check: Check,
  shield: Shield,
  sidebar: SidebarSimple,
  folder: Folder,
  close: X,
  more: DotsThree,
  stop: Stop,
  copy: Copy,
  alert: Warning,
  info: Info,
  paperclip: Paperclip,
  ticket: Ticket,
  repeat: ArrowsClockwise,
  gear: Gear,
  chat: ChatCircle,
  back: ArrowLeft,
  next: ArrowRight,
  compass: Compass,
} satisfies Record<string, ComponentType<IconProps>>;

export type IconName = keyof typeof icons;
export const iconNames = Object.keys(icons) as IconName[];

export function Icon({ name, size = 16, label }: { name: IconName; size?: number; label?: string }) {
  const Glyph = icons[name];
  return <Glyph size={size} weight="regular" role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : true} />;
}
