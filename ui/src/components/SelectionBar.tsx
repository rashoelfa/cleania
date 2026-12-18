import { Button, makeStyles, tokens } from "@fluentui/react-components";
import { Delete20Regular, Dismiss16Regular } from "@fluentui/react-icons";
import { formatBytes, formatCount } from "../lib/format";

const useStyles = makeStyles({
  bar: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "12px",
    padding: "6px 12px",
    borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
    animationName: {
      from: { opacity: 0, transform: "translateY(8px)" },
      to: { opacity: 1, transform: "translateY(0)" },
    },
    animationDuration: "140ms",
    animationTimingFunction: "ease-out",
    "@media (prefers-reduced-motion: reduce)": {
      animationDuration: "0ms",
    },
  },
  info: {
    fontSize: tokens.fontSizeBase300,
    fontWeight: tokens.fontWeightSemibold,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
  },
  actions: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
  },
});

export interface SelectionBarProps {
  count: number;
  totalBytes: number;
  onRecycle: () => void;
  onDeletePermanent: () => void;
  onClear: () => void;
}

export function SelectionBar({
  count,
  totalBytes,
  onRecycle,
  onDeletePermanent,
  onClear,
}: SelectionBarProps) {
  const styles = useStyles();
  if (count <= 0) return null;

  return (
    <div className={styles.bar} role="region" aria-label="Selected items">
      <div className={styles.info}>
        {formatCount(count)} {count === 1 ? "item" : "items"} ·{" "}
        {formatBytes(totalBytes)}
      </div>
      <div className={styles.actions}>
        <Button
          size="small"
          appearance="primary"
          icon={<Delete20Regular />}
          onClick={onRecycle}
        >
          Move to Recycle Bin
        </Button>
        <Button size="small" appearance="secondary" onClick={onDeletePermanent}>
          Delete permanently…
        </Button>
        <Button
          size="small"
          appearance="subtle"
          icon={<Dismiss16Regular />}
          onClick={onClear}
        >
          Clear
        </Button>
      </div>
    </div>
  );
}
