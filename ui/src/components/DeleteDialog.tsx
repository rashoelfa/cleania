import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Spinner,
  makeStyles,
  tokens,
} from "@fluentui/react-components";
import { formatBytes } from "../lib/format";
import type { PendingDelete } from "../state/AnalyzerContext";

const useStyles = makeStyles({
  warning: {
    color: tokens.colorPaletteRedForeground1,
    fontWeight: tokens.fontWeightSemibold,
    marginBottom: "8px",
  },
  summary: {
    marginBottom: "8px",
    fontVariantNumeric: "tabular-nums",
  },
  pathList: {
    listStyleType: "none",
    margin: 0,
    padding: "8px 10px",
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground3,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    display: "flex",
    flexDirection: "column",
    gap: "4px",
  },
  pathItem: {
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  more: {
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground3,
    marginTop: "2px",
  },
  dangerBtn: {
    backgroundColor: tokens.colorPaletteRedBackground3,
    color: tokens.colorNeutralForegroundOnBrand,
    ":hover": {
      backgroundColor: tokens.colorPaletteRedForeground1,
      color: tokens.colorNeutralForegroundOnBrand,
    },
  },
});

export interface DeleteDialogProps {
  pending: PendingDelete | null;
  deleting: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}

const MAX_PATHS = 8;

export function DeleteDialog({
  pending,
  deleting,
  onCancel,
  onConfirm,
}: DeleteDialogProps) {
  const styles = useStyles();
  if (!pending) return null;

  const visible = pending.items.slice(0, MAX_PATHS);
  const extra = pending.items.length - visible.length;
  const noun = pending.items.length === 1 ? "item" : "items";

  return (
    <Dialog
      open={Boolean(pending)}
      onOpenChange={(_ev, data) => {
        if (!data.open && !deleting) onCancel();
      }}
    >
      <DialogSurface>
        <DialogBody>
          <DialogTitle>
            {pending.permanent
              ? `Delete ${pending.items.length} ${noun} permanently?`
              : `Move ${pending.items.length} ${noun} to the Recycle Bin?`}
          </DialogTitle>
          <DialogContent>
            {pending.permanent && (
              <div className={styles.warning}>This can&apos;t be undone.</div>
            )}
            <div className={styles.summary}>
              Total size: <strong>{formatBytes(pending.totalBytes)}</strong>
            </div>
            <ul className={styles.pathList}>
              {visible.map((item) => (
                <li
                  key={item.id}
                  className={styles.pathItem}
                  title={item.path}
                >
                  {item.path}
                </li>
              ))}
              {extra > 0 && (
                <li className={styles.more}>and {extra} more</li>
              )}
            </ul>
          </DialogContent>
          <DialogActions>
            <Button appearance="secondary" onClick={onCancel} disabled={deleting}>
              Cancel
            </Button>
            <Button
              appearance="primary"
              className={pending.permanent ? styles.dangerBtn : undefined}
              onClick={onConfirm}
              disabled={deleting}
              icon={deleting ? <Spinner size="tiny" /> : undefined}
            >
              {pending.permanent ? "Delete permanently" : "Move to Recycle Bin"}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
