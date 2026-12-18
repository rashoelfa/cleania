import {
  Button,
  Text,
  makeStyles,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { Delete20Regular, Dismiss16Regular } from "@fluentui/react-icons";
import { formatBytes, formatCount } from "../lib/format";

const useStyles = makeStyles({
  bar: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    flexShrink: 0,
    animationName: {
      from: { opacity: 0, transform: "translateY(8px)" },
      to: { opacity: 1, transform: "translateY(0)" },
    },
    animationDuration: tokens.durationFaster,
    animationTimingFunction: tokens.curveDecelerateMid,
    "@media (prefers-reduced-motion: reduce)": {
      animationDuration: "0ms",
    },
    "@media (forced-colors: active)": {
      borderTopColor: "CanvasText",
    },
  },
  info: {
    ...typographyStyles.body1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
  },
  actions: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
  },
  dangerOutline: {
    color: tokens.colorStatusDangerForeground1,
    ...shorthands.borderColor(tokens.colorStatusDangerBorder1),
    ":hover": {
      color: tokens.colorStatusDangerForeground1,
      backgroundColor: tokens.colorStatusDangerBackground1,
      ...shorthands.borderColor(tokens.colorStatusDangerBorder2),
    },
    ":active": {
      color: tokens.colorStatusDangerForeground1,
      backgroundColor: tokens.colorStatusDangerBackground2,
      ...shorthands.borderColor(tokens.colorStatusDangerBorder2),
    },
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
      <Text className={styles.info}>
        {formatCount(count)} {count === 1 ? "item" : "items"} ·{" "}
        {formatBytes(totalBytes)}
      </Text>
      <div className={styles.actions}>
        <Button
          size="small"
          appearance="primary"
          icon={<Delete20Regular />}
          onClick={onRecycle}
        >
          Move to Recycle Bin
        </Button>
        <Button
          size="small"
          appearance="outline"
          className={styles.dangerOutline}
          onClick={onDeletePermanent}
        >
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
