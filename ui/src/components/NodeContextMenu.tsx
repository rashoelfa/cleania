import { useMemo } from "react";
import {
  Menu,
  MenuDivider,
  MenuItem,
  MenuList,
  MenuPopover,
  makeStyles,
  tokens,
} from "@fluentui/react-components";
import {
  ArrowExport16Regular,
  ArrowSync16Regular,
  Copy16Regular,
  Delete16Regular,
  FolderOpen16Regular,
  Open16Regular,
  ZoomIn16Regular,
} from "@fluentui/react-icons";
import type { NodeView } from "../types";

const useStyles = makeStyles({
  dangerItem: {
    color: tokens.colorStatusDangerForeground1,
    ":hover": {
      color: tokens.colorStatusDangerForeground1,
    },
  },
});

export interface ContextMenuState {
  node: NodeView;
  path: string;
  x: number;
  y: number;
}

export interface NodeContextMenuProps {
  state: ContextMenuState | null;
  onClose: () => void;
  onOpen: (path: string) => void;
  onReveal: (path: string) => void;
  onCopyPath: (path: string) => void;
  onZoom?: (node: NodeView) => void;
  onRescan?: (node: NodeView) => void;
  onExport?: (node: NodeView) => void;
  scanning?: boolean;
  exporting?: boolean;
  onRecycle: (node: NodeView) => void;
  onDeletePermanent: (node: NodeView) => void;
}

export function NodeContextMenu({
  state,
  onClose,
  onOpen,
  onReveal,
  onCopyPath,
  onZoom,
  onRescan,
  onExport,
  scanning = false,
  exporting = false,
  onRecycle,
  onDeletePermanent,
}: NodeContextMenuProps) {
  const styles = useStyles();
  const target = useMemo(
    () =>
      state && {
        getBoundingClientRect: () => new DOMRect(state.x, state.y, 0, 0),
      },
    [state]
  );

  if (!state) return null;

  return (
    <Menu
      open={Boolean(state)}
      onOpenChange={(_ev, data) => {
        if (!data.open) onClose();
      }}
      positioning={{ target, position: "below", align: "start" }}
    >
      <MenuPopover>
        <MenuList>
          <MenuItem
            icon={<Open16Regular />}
            onClick={() => {
              onOpen(state.path);
              onClose();
            }}
          >
            Open
          </MenuItem>
          <MenuItem
            icon={<FolderOpen16Regular />}
            onClick={() => {
              onReveal(state.path);
              onClose();
            }}
          >
            Show in Explorer
          </MenuItem>
          <MenuItem
            icon={<Copy16Regular />}
            onClick={() => {
              onCopyPath(state.path);
              onClose();
            }}
          >
            Copy path
          </MenuItem>
          {state.node.isDir && onZoom && (
            <MenuItem
              icon={<ZoomIn16Regular />}
              onClick={() => {
                onZoom(state.node);
                onClose();
              }}
            >
              Zoom treemap here
            </MenuItem>
          )}
          {state.node.isDir && onRescan && (
            <MenuItem
              icon={<ArrowSync16Regular />}
              disabled={scanning}
              onClick={() => {
                onRescan(state.node);
                onClose();
              }}
            >
              Rescan folder
            </MenuItem>
          )}
          {state.node.isDir && onExport && (
            <MenuItem
              icon={<ArrowExport16Regular />}
              disabled={exporting || scanning}
              onClick={() => {
                onExport(state.node);
                onClose();
              }}
            >
              Export to CSV…
            </MenuItem>
          )}
          <MenuDivider />
          <MenuItem
            icon={<Delete16Regular />}
            onClick={() => {
              onRecycle(state.node);
              onClose();
            }}
          >
            Move to Recycle Bin
          </MenuItem>
          <MenuItem
            className={styles.dangerItem}
            icon={<Delete16Regular />}
            onClick={() => {
              onDeletePermanent(state.node);
              onClose();
            }}
          >
            Delete permanently…
          </MenuItem>
        </MenuList>
      </MenuPopover>
    </Menu>
  );
}
