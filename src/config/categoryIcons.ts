import {
  Activity,
  BookOpen,
  Bot,
  Box,
  Briefcase,
  Brush,
  Bug,
  Calculator,
  CalendarDays,
  Camera,
  ChartLine,
  Clapperboard,
  Clock,
  Cloud,
  Code,
  Coffee,
  Compass,
  Database,
  Download,
  Dumbbell,
  EyeOff,
  FileText,
  Film,
  FolderOpen,
  Gamepad2,
  GitBranch,
  Globe,
  GraduationCap,
  HardDrive,
  Headphones,
  Heart,
  Image,
  Languages,
  Lock,
  Mail,
  MessageCircle,
  MessagesSquare,
  Mic,
  Monitor,
  MoreHorizontal,
  Music,
  Newspaper,
  NotebookPen,
  Palette,
  PenLine,
  PenTool,
  Presentation,
  Rss,
  Search,
  Server,
  Shield,
  ShoppingCart,
  Sparkles,
  Table2,
  Tag,
  Terminal,
  Tv,
  Video,
  Wallet,
  Wrench,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { ChartOffIcon } from "../components/icons/ChartOffIcon";

export const CATEGORY_ICONS: Record<string, LucideIcon> = {
  // 开发
  Code,
  Terminal,
  Database,
  GitBranch,
  Bug,
  Server,
  Cloud,
  Bot,
  // 浏览与资讯
  Globe,
  Search,
  Compass,
  Newspaper,
  Rss,
  // 沟通与协作
  MessageCircle,
  MessagesSquare,
  Mail,
  CalendarDays,
  // 办公与写作
  Briefcase,
  FileText,
  Table2,
  Presentation,
  NotebookPen,
  PenLine,
  Calculator,
  ChartLine,
  // 设计与创作
  Brush,
  Palette,
  PenTool,
  Box,
  Image,
  Camera,
  Clapperboard,
  // 影音与娱乐
  Gamepad2,
  Music,
  Headphones,
  Mic,
  Film,
  Video,
  Tv,
  // 学习
  GraduationCap,
  BookOpen,
  Languages,
  // 生活
  Heart,
  Coffee,
  Dumbbell,
  ShoppingCart,
  Wallet,
  // 文件与系统
  Download,
  FolderOpen,
  HardDrive,
  Shield,
  Lock,
  Activity,
  Clock,
  Wrench,
  // 通用
  Sparkles,
  Monitor,
  MoreHorizontal,
  EyeOff,
  ChartOff: ChartOffIcon,
  Tag,
};

export const ICON_NAMES = Object.keys(CATEGORY_ICONS);

export function resolveCategoryIcon(name: string | undefined | null): LucideIcon {
  if (!name) return Tag;
  return CATEGORY_ICONS[name] ?? Tag;
}

/** Colors that a new category or super-category gets one of at random. The first 18 go by hue
 *  from red to pink, and so do the 9 softer colors after them. The default colors of the
 *  built-in categories and super-categories are all here, so a user who changed a color can
 *  choose the default again. Each color is at least 3:1 on every card color in the light and
 *  dark themes. */
export const CATEGORY_COLORS = [
  "#d53058", // rose
  "#f9593e", // red
  "#ba4c02", // design
  "#bd7f00", // amber
  "#4c7601", // olive
  "#2fa534", // social
  "#098a6c", // teal
  "#058da9", // cyan
  "#0297df", // sky
  "#4d7dfa", // browse
  "#6460e9", // indigo
  "#8e68d2", // office
  "#8b46d2", // code
  "#9347c1", // work
  "#ba77c7", // workchat
  "#b135a7", // game
  "#d45abb", // play
  "#b3609f", // video
  "#e36586", // pink
  "#aa6c73", // dusty rose
  "#cf7855", // terracotta
  "#936140", // brown
  "#719565", // sage
  "#457650", // forest
  "#735fad", // muted violet
  "#c665e3", // orchid
  "#ca3589", // magenta
];

/** Grays: the default colors of the built-in `other`, `private` and `hidden` categories. */
const CATEGORY_GRAYS = ["#918f88", "#5f6c74", "#64748b"];

/** The colors in the color picker, with the grays last. */
export const CATEGORY_PALETTE = [...CATEGORY_COLORS, ...CATEGORY_GRAYS];
