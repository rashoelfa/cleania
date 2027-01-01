import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarBody,
  ProgressBar,
  Spinner,
  Text,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { formatBytes, formatDeleteProgressText } from "../lib/format";
import {
  useDeleteProgress,
  type PendingDelete,
} from "../state/AnalyzerContext";

const useStyles = makeStyles({
  title: {
    ...typographyStyles.subtitle1,
  },
  content: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalS,
  },
  summary: {
    ...typographyStyles.body1,
    fontVariantNumeric: "tabular-nums",
  },
  pathList: {
    listStyleType: "none",
    ...shorthands.margin(0),
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalMNudge,
    paddingRight: tokens.spacingHorizontalMNudge,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground3,
    ...shorthands.border(
      tokens.strokeWidthThin,
      "solid",
      tokens.colorNeutralStroke2
    ),
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
  },
  pathItem: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  more: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground3,
    marginTop: tokens.spacingVerticalXXS,
  },
  progressBox: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
    minWidth: 0,
  },
  progressText: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
    minWidth: 0,
  },
  progressStatus: {
    ...typographyStyles.body1,
    fontVariantNumeric: "tabular-nums",
  },
  progressPath: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  actionBtn: {
    whiteSpace: "nowrap",
    minWidth: "fit-content",
  },
  dangerBtn: {
    backgroundColor: tokens.colorStatusDangerBackground3,
    color: tokens.colorNeutralForegroundOnBrand,
    ...shorthands.borderColor("transparent"),
    ":hover": {
      backgroundColor: tokens.colorStatusDangerBackground3Hover,
      color: tokens.colorNeutralForegroundOnBrand,
    },
    ":active": {
      backgroundColor: tokens.colorStatusDangerBackground3Pressed,
      color: tokens.colorNeutralForegroundOnBrand,
    },
  },
});

export interface DeleteDialogProps {
  pending: PendingDelete | null;
  deleting: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  onStop: () => void;
}

const MAX_PATHS = 8;

export function DeleteDialog({
  pending,
  deleting,
  onCancel,
  onConfirm,
  onStop,
}: DeleteDialogProps) {
  const styles = useStyles();
  const { progress, stopping } = useDeleteProgress();
  if (!pending) return null;

  const visible = pending.items.slice(0, MAX_PATHS);
  const extra = pending.items.length - visible.length;
  const noun = pending.items.length === 1 ? "item" : "items";
  const total = progress?.total ?? pending.items.length;
  const done = progress?.done ?? 0;
  const currentPath = progress?.current ?? pending.items[0]?.path ?? "";

  return (
    <Dialog
      open={Boolean(pending)}
      onOpenChange={(_ev, data) => {
        if (!data.open && !deleting) onCancel();
      }}
    >
      <DialogSurface>
        <DialogBody>
          <DialogTitle className={styles.title}>
            {pending.permanent
              ? `Delete ${pending.items.length} ${noun} permanently?`
              : `Move ${pending.items.length} ${noun} to the Recycle Bin?`}
          </DialogTitle>
          <DialogContent className={styles.content}>
            {pending.permanent && (
              <MessageBar intent="error">
                <MessageBarBody>This can&apos;t be undone.</MessageBarBody>
              </MessageBar>
            )}
            {pending.cloud && (
              <MessageBar intent="warning">
                <MessageBarBody>
                  {pending.items.length === 1
                    ? "This item syncs with a cloud service like OneDrive, or contains files that do. Deleting it here also deletes the synced files from the cloud and your other devices."
                    : "Some of these items sync with a cloud service like OneDrive, or contain files that do. Deleting them here also deletes the synced files from the cloud and your other devices."}
                </MessageBarBody>
              </MessageBar>
            )}
            <Text className={styles.summary}>
              Space on disk: <strong>{formatBytes(pending.totalBytes)}</strong>
            </Text>
            {deleting ? (
              <div className={styles.progressBox}>
                <div className={styles.progressText} aria-live="polite">
                  <Text className={styles.progressStatus}>
                    {formatDeleteProgressText(done, total, pending.permanent)}
                  </Text>
                  <Text className={styles.progressPath} title={currentPath}>
                    {currentPath || "\u00a0"}
                  </Text>
                </div>
                <ProgressBar
                  value={total > 1 ? done / total : undefined}
                  aria-label={
                    pending.permanent
                      ? "Delete progress"
                      : "Recycle Bin progress"
                  }
                />
              </div>
            ) : (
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
            )}
          </DialogContent>
          <DialogActions position="end">
            {deleting ? (
              <Button
                appearance="secondary"
                className={styles.actionBtn}
                onClick={onStop}
                disabled={total <= 1 || stopping}
              >
                {stopping ? "Stopping…" : "Stop"}
              </Button>
            ) : (
              <Button
                appearance="secondary"
                className={styles.actionBtn}
                onClick={onCancel}
              >
                Cancel
              </Button>
            )}
            <Button
              appearance="primary"
              className={mergeClasses(
                styles.actionBtn,
                pending.permanent && styles.dangerBtn
              )}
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
