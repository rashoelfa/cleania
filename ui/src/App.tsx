import { useCallback, useEffect, useId, useState } from "react";
import {
  Badge,
  Button,
  FluentProvider,
  Tab,
  TabList,
  Toast,
  ToastBody,
  ToastTitle,
  Toaster,
  makeStyles,
  mergeClasses,
  tokens,
  useToastController,
  webDarkTheme,
  webLightTheme,
} from "@fluentui/react-components";
import {
  Broom20Regular,
  CopySelect20Regular,
  HardDrive20Regular,
  Shield16Regular,
  ShieldCheckmark16Filled,
} from "@fluentui/react-icons";
import { DeleteDialog } from "./components/DeleteDialog";
import { UpdateBanner } from "./components/UpdateBanner";
import * as ipc from "./ipc";
import { AnalyzePage } from "./pages/Analyze/AnalyzePage";
import { CleanerPage } from "./pages/Cleaner/CleanerPage";
import { DuplicatesPage } from "./pages/Duplicates/DuplicatesPage";
import {
  AnalyzerProvider,
  useAnalyzer,
  type ToastNotice,
} from "./state/AnalyzerContext";
import type { AppInfo } from "./types";

type NavPage = "analyze" | "duplicates" | "cleaner";

const useStyles = makeStyles({
  shell: {
    display: "flex",
    width: "100vw",
    height: "100vh",
    minWidth: "960px",
    minHeight: "600px",
    overflow: "hidden",
    backgroundColor: tokens.colorNeutralBackground2,
    color: tokens.colorNeutralForeground1,
    fontFamily: '"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif',
  },
  shellMica: {
    backgroundColor: "transparent",
  },
  nav: {
    width: "200px",
    flexShrink: 0,
    display: "flex",
    flexDirection: "column",
    justifyContent: "space-between",
    padding: "12px 8px",
    backgroundColor: "transparent",
  },
  navTop: {
    display: "flex",
    flexDirection: "column",
    gap: "8px",
  },
  brand: {
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    fontSize: tokens.fontSizeBase400,
    fontWeight: tokens.fontWeightSemibold,
    padding: "4px 10px 8px",
    color: tokens.colorNeutralForeground1,
  },
  navFooter: {
    padding: "8px 6px 2px",
    borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
    display: "flex",
    flexDirection: "column",
    gap: "6px",
  },
  adminBadgeRow: {
    display: "flex",
    alignItems: "center",
    gap: "6px",
    padding: "2px 4px",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
  },
  content: {
    flex: 1,
    minWidth: 0,
    minHeight: 0,
    margin: "8px 8px 8px 0",
    borderRadius: tokens.borderRadiusMedium,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
    overflow: "hidden",
    display: "flex",
    flexDirection: "column",
  },
  contentMicaLight: {
    backgroundColor: "rgba(255, 255, 255, 0.76)",
  },
  contentMicaDark: {
    backgroundColor: "rgba(32, 32, 32, 0.76)",
  },
  pageSlot: {
    flex: 1,
    minHeight: 0,
    minWidth: 0,
    display: "flex",
    flexDirection: "column",
  },
  hidden: {
    display: "none",
  },
});

function usePrefersDark(): boolean {
  const [isDark, setIsDark] = useState<boolean>(() => {
    if (typeof window === "undefined") return false;
    const params = new URLSearchParams(window.location.search);
    if (params.get("theme") === "dark") return true;
    if (params.get("theme") === "light") return false;
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  });

  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    if (params.get("theme") === "dark" || params.get("theme") === "light") {
      return;
    }
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (e: MediaQueryListEvent) => setIsDark(e.matches);
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, []);

  return isDark;
}

interface ShellInnerProps {
  isDark: boolean;
  appInfo: AppInfo;
  onRefreshAppInfo: () => void;
  onToast: (t: ToastNotice) => void;
}

function ShellInner({
  isDark,
  appInfo,
  onRefreshAppInfo,
  onToast,
}: ShellInnerProps) {
  const styles = useStyles();
  const { pendingDelete, deleting, cancelDelete, confirmDelete } =
    useAnalyzer();

  const [page, setPage] = useState<NavPage>("analyze");
  const [cleanerVisited, setCleanerVisited] = useState(false);

  const selectPage = (next: NavPage) => {
    setPage(next);
    if (next === "cleaner") setCleanerVisited(true);
  };

  const handleRelaunchAdmin = async () => {
    try {
      await ipc.relaunchAdmin();
      onRefreshAppInfo();
    } catch (err) {
      onToast({
        intent: "error",
        title: "Could not restart as administrator",
        body: String(err),
      });
    }
  };

  return (
    <div
      className={mergeClasses(styles.shell, appInfo.mica && styles.shellMica)}
    >
      <nav className={styles.nav} aria-label="Main navigation">
        <div className={styles.navTop}>
          <div className={styles.brand}>Cleania</div>
          <TabList
            vertical
            selectedValue={page}
            onTabSelect={(_ev, data) => selectPage(data.value as NavPage)}
          >
            <Tab value="analyze" icon={<HardDrive20Regular />}>
              Analyze
            </Tab>
            <Tab value="duplicates" icon={<CopySelect20Regular />}>
              Duplicates
            </Tab>
            <Tab value="cleaner" icon={<Broom20Regular />}>
              Cleaner
            </Tab>
          </TabList>
        </div>

        <div className={styles.navFooter}>
          {appInfo.admin ? (
            <div className={styles.adminBadgeRow}>
              <ShieldCheckmark16Filled
                style={{ color: tokens.colorBrandForeground1 }}
              />
              <Badge appearance="tint" color="brand" size="small">
                Administrator
              </Badge>
            </div>
          ) : (
            <Button
              size="small"
              appearance="subtle"
              icon={<Shield16Regular />}
              onClick={() => void handleRelaunchAdmin()}
              style={{
                justifyContent: "flex-start",
                whiteSpace: "nowrap",
              }}
            >
              Restart as administrator
            </Button>
          )}
        </div>
      </nav>

      <main
        className={mergeClasses(
          styles.content,
          appInfo.mica &&
            (isDark ? styles.contentMicaDark : styles.contentMicaLight)
        )}
      >
        <UpdateBanner />
        <div
          className={mergeClasses(
            styles.pageSlot,
            page !== "analyze" && styles.hidden
          )}
        >
          <AnalyzePage isDark={isDark} onToast={onToast} />
        </div>

        <div
          className={mergeClasses(
            styles.pageSlot,
            page !== "duplicates" && styles.hidden
          )}
        >
          <DuplicatesPage
            onGoAnalyze={() => selectPage("analyze")}
            onToast={onToast}
          />
        </div>

        {cleanerVisited && (
          <div
            className={mergeClasses(
              styles.pageSlot,
              page !== "cleaner" && styles.hidden
            )}
          >
            <CleanerPage onAdminChanged={onRefreshAppInfo} />
          </div>
        )}
      </main>

      <DeleteDialog
        pending={pendingDelete}
        deleting={deleting}
        onCancel={cancelDelete}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}

export function App() {
  const isDark = usePrefersDark();
  const toasterId = useId();
  const { dispatchToast } = useToastController(toasterId);

  const [info, setInfo] = useState<AppInfo>({
    version: "0.2.0",
    admin: false,
    mica: false,
    launchedFromWsl: false,
  });

  const refreshAppInfo = useCallback(() => {
    ipc
      .appInfo()
      .then((res) => {
        setInfo(res);
        document.documentElement.dataset.mica = res.mica ? "true" : "false";
      })
      .catch(() => {
        // ignore
      });
  }, []);

  useEffect(() => {
    refreshAppInfo();
  }, [refreshAppInfo]);

  const handleToast = useCallback(
    (notice: ToastNotice) => {
      dispatchToast(
        <Toast>
          <ToastTitle>{notice.title}</ToastTitle>
          {notice.body && <ToastBody>{notice.body}</ToastBody>}
        </Toast>,
        {
          intent: notice.intent,
          timeout: notice.intent === "error" ? 6000 : 3500,
        }
      );
    },
    [dispatchToast]
  );

  return (
    <FluentProvider
      theme={isDark ? webDarkTheme : webLightTheme}
      style={{
        backgroundColor: info.mica ? "transparent" : undefined,
        height: "100%",
      }}
    >
      <AnalyzerProvider onToast={handleToast}>
        <ShellInner
          isDark={isDark}
          appInfo={info}
          onRefreshAppInfo={refreshAppInfo}
          onToast={handleToast}
        />
      </AnalyzerProvider>
      <Toaster toasterId={toasterId} position="bottom-end" />
    </FluentProvider>
  );
}
