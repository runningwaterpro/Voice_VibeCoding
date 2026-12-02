/**
 * 通用遥控器示意：布局清单驱动的渲染器数据模型。
 *
 * 渲染器（RemoteSchematic.vue）只认这份清单：按 kind 复用小米的现有样式类
 * （key-cap / dpad / vol-rocker 等），不引入新的视觉模式。
 */

/** 键帽形态：决定复用哪组小米样式类 */
export type RemoteKeyKind = "cap-sm" | "cap-md" | "dpad" | "vol";

export interface RemoteKeySpec {
  /** buttonId：与按键映射、实体键事件对齐的键名 */
  id: string;
  /** 显示名 / aria-label */
  label: string;
  kind: RemoteKeyKind;
  /** 虚拟画布坐标（px），左上角为原点 */
  x: number;
  y: number;
  /**
   * SVG path 列表（24×24 viewBox，描边风，与小米键帽图标一致）；
   * dpad 方向键与确定键不需要图标。
   */
  icon?: string[];
}

export interface RemoteLayout {
  label?: string;
  /** 画布尺寸（px） */
  width: number;
  height: number;
  keys: RemoteKeySpec[];
}
