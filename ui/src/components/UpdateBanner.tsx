import { useEffect, useState } from "react";
import {
  Button,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  ProgressBar,
  Text,
  makeStyles,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  check,
  type DownloadEvent,
  type Update,
} from "@tauri-apps/plugin-updater";
import { isTauriHost } from "../ipc";
import { formatBytes } from "../lib/format";

const useStyles = makeStyles({
  bar: {
    flexShrink: 0,
    borderRadius: tokens.borderRadiusNone,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
  },
  body: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
  },
  progressRow: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalMNudge,
  },
  progressBar: {
    flex: 1,
    maxWidth: "280px",
  },
  bytes: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
    whiteSpace: "nowrap",
  },
});

type BannerState =
  | { kind: "idle" }
  | { kind: "available"; update: Update }
  | {
      kind: "downloading";
      update: Update;
      downloaded: number;
      total: number | null;
      finished: boolean;
    }
  | { kind: "error"; update: Update; message: string }
  | { kind: "dismissed" };

export function UpdateBanner() {
  const styles = useStyles();
  const [state, setState] = useState<BannerState>({ kind: "idle" });

  useEffect(() => {
    if (!isTauriHost()) return;
    let active = true;
    check()
      .then((update) => {
        if (!active) {
          void update?.close();
          return;
        }
        if (update) {
          setState({ kind: "available", update });
        }
      })
      .catch((err) => {
        console.warn("Update check failed:", err);
      });
    return () => {
      active = false;
    };
  }, []);

  if (state.kind === "idle" || state.kind === "dismissed") {
    return null;
  }

  const { update } = state;

  const handleDismiss = () => {
    void update.close();
    setState({ kind: "dismissed" });
  };

  const handleInstall = async () => {
    setState({
      kind: "downloading",
      update,
      downloaded: 0,
      total: null,
      finished: false,
    });
    let downloaded = 0;
    let total: number | null = null;
    try {
      await update.downloadAndInstall((event: DownloadEvent) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? null;
          downloaded = 0;
          setState({
            kind: "downloading",
            update,
            downloaded,
            total,
            finished: false,
          });
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          setState({
            kind: "downloading",
            update,
            downloaded,
            total,
            finished: false,
          });
        } else if (event.event === "Finished") {
          setState({
            kind: "downloading",
            update,
            downloaded: total ?? downloaded,
            total,
            finished: true,
          });
        }
      });
      await relaunch();
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      setState({ kind: "error", update, message });
    }
  };

  if (state.kind === "downloading") {
    const hasTotal = state.total !== null && state.total > 0;
    const ratio = hasTotal
      ? Math.min(state.downloaded / state.total!, 1)
      : undefined;
    return (
      <MessageBar className={styles.bar} intent="info" layout="multiline">
        <MessageBarBody className={styles.body}>
          <Text>
            {state.finished
              ? `Installing Cleania ${update.version}…`
              : `Downloading Cleania ${update.version}…`}
          </Text>
          <div className={styles.progressRow}>
            <ProgressBar
              className={styles.progressBar}
              value={state.finished ? 1 : ratio}
            />
            {hasTotal && (
              <Text className={styles.bytes}>
                {formatBytes(state.downloaded)} / {formatBytes(state.total!)}
              </Text>
            )}
          </div>
        </MessageBarBody>
      </MessageBar>
    );
  }

  if (state.kind === "error") {
    return (
      <MessageBar className={styles.bar} intent="error">
        <MessageBarBody>
          Could not update Cleania: {state.message}
        </MessageBarBody>
        <MessageBarActions>
          <Button
            size="small"
            appearance="primary"
            onClick={() => void handleInstall()}
          >
            Try again
          </Button>
          <Button size="small" appearance="subtle" onClick={handleDismiss}>
            Later
          </Button>
        </MessageBarActions>
      </MessageBar>
    );
  }

  return (
    <MessageBar className={styles.bar} intent="info">
      <MessageBarBody>Cleania {update.version} is available.</MessageBarBody>
      <MessageBarActions>
        <Button
          size="small"
          appearance="primary"
          onClick={() => void handleInstall()}
        >
          Restart and update
        </Button>
        <Button size="small" appearance="subtle" onClick={handleDismiss}>
          Later
        </Button>
      </MessageBarActions>
    </MessageBar>
  );
}
