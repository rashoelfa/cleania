import { useCallback, useEffect, useId, useState } from "react";
import {
  AppItemStatic,
  Badge,
  Button,
  FluentProvider,
  NavDrawer,
  NavDrawerBody,
  NavDrawerFooter,
  NavDrawerHeader,
  NavItem,
  Toast,
  ToastBody,
  ToastTitle,
  Toaster,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
  useToastController,
  webDarkTheme,
  webLightTheme,
  type Theme,
} from "@fluentui/react-components";
import {
  Broom20Filled,
  Broom20Regular,
  CopySelect20Filled,
  CopySelect20Regular,
  HardDrive20Filled,
  HardDrive20Regular,
  Shield16Regular,
  ShieldCheckmark16Filled,
  Sparkle20Filled,
  bundleIcon,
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

const WINDOWS_FONT_BASE =
  '"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, sans-serif';

const cleaniaLightTheme: Theme = {
  ...webLightTheme,
  fontFamilyBase: WINDOWS_FONT_BASE,
};

const cleaniaDarkTheme: Theme = {
  ...webDarkTheme,
  fontFamilyBase: WINDOWS_FONT_BASE,
};

const AnalyzeIcon = bundleIcon(HardDrive20Filled, HardDrive20Regular);
const DuplicatesIcon = bundleIcon(CopySelect20Filled, CopySelect20Regular);
const CleanerIcon = bundleIcon(Broom20Filled, Broom20Regular);

const useStyles = makeStyles({
  provider: {
    height: "100%",
  },
  providerMica: {
    backgroundColor: "transparent",
  },
  shell: {
    display: "flex",
    width: "100vw",
    height: "100vh",
    minWidth: "960px",
    minHeight: "600px",
    overflow: "hidden",
    backgroundColor: tokens.colorNeutralBackground2,
    color: tokens.colorNeutralForeground1,
  },
  shellMica: {
    backgroundColor: "transparent",
  },
  navDrawer: {
    width: "220px",
    flexShrink: 0,
    backgroundColor: "transparent",
    borderRightStyle: "none",
  },
  navHeader: {
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
  },
  appItem: {
    ...typographyStyles.subtitle2,
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    color: tokens.colorNeutralForeground1,
    backgroundColor: "transparent",
  },
  appIcon: {
    color: tokens.colorBrandForeground1,
    display: "inline-flex",
    alignItems: "center",
  },
  navBody: {
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    rowGap: tokens.spacingVerticalXXS,
  },
  navItem: {
    backgroundColor: "transparent",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
    ":active": {
      backgroundColor: tokens.colorSubtleBackgroundPressed,
    },
  },
  navItemSelected: {
    backgroundColor: tokens.colorSubtleBackgroundSelected,
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  navFooter: {
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
  },
  adminBadgeRow: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
  },
  adminIcon: {
    color: tokens.colorBrandForeground1,
    flexShrink: 0,
  },
  adminBtn: {
    justifyContent: "flex-start",
    whiteSpace: "nowrap",
  },
  content: {
    flex: 1,
    minWidth: 0,
    minHeight: 0,
    marginTop: tokens.spacingVerticalS,
    borderTopLeftRadius: tokens.borderRadiusLarge,
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke2,
    borderLeftWidth: tokens.strokeWidthThin,
    borderLeftStyle: "solid",
    borderLeftColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground1,
    overflow: "hidden",
    display: "flex",
    flexDirection: "column",
    "@media (forced-colors: active)": {
      ...shorthands.borderColor("CanvasText"),
    },
  },
  contentMica: {
    backgroundColor: tokens.colorNeutralBackgroundAlpha2,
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
  const { pendingDelete, deleting, cancelDelete, confirmDelete, scanCount } =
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
      <NavDrawer
        open
        type="inline"
        selectedValue={page}
        onNavItemSelect={(_ev, data) => {
          if (data.value) {
            selectPage(data.value as NavPage);
          }
        }}
        className={styles.navDrawer}
        aria-label="Main navigation"
      >
        <NavDrawerHeader className={styles.navHeader}>
          <AppItemStatic
            className={styles.appItem}
            icon={
              <span className={styles.appIcon}>
                <Sparkle20Filled />
              </span>
            }
          >
            Cleania
          </AppItemStatic>
        </NavDrawerHeader>

        <NavDrawerBody className={styles.navBody}>
          <NavItem
            value="analyze"
            icon={<AnalyzeIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "analyze" && styles.navItemSelected
            )}
          >
            Analyze
          </NavItem>
          <NavItem
            value="duplicates"
            icon={<DuplicatesIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "duplicates" && styles.navItemSelected
            )}
          >
            Duplicates
          </NavItem>
          <NavItem
            value="cleaner"
            icon={<CleanerIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "cleaner" && styles.navItemSelected
            )}
          >
            Cleaner
          </NavItem>
        </NavDrawerBody>

        <NavDrawerFooter className={styles.navFooter}>
          {appInfo.admin ? (
            <div className={styles.adminBadgeRow}>
              <ShieldCheckmark16Filled className={styles.adminIcon} />
              <Badge appearance="tint" color="brand" size="small">
                Administrator
              </Badge>
            </div>
          ) : (
            <Button
              size="small"
              appearance="subtle"
              icon={<Shield16Regular />}
              className={styles.adminBtn}
              onClick={() => void handleRelaunchAdmin()}
            >
              Restart as administrator
            </Button>
          )}
        </NavDrawerFooter>
      </NavDrawer>

      <main
        className={mergeClasses(
          styles.content,
          appInfo.mica && styles.contentMica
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

        {(cleanerVisited || scanCount > 0) && (
          <div
            className={mergeClasses(
              styles.pageSlot,
              page !== "cleaner" && styles.hidden
            )}
          >
            <CleanerPage onAdminChanged={onRefreshAppInfo} scanToken={scanCount} />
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
  const styles = useStyles();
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
      theme={isDark ? cleaniaDarkTheme : cleaniaLightTheme}
      className={mergeClasses(
        styles.provider,
        info.mica && styles.providerMica
      )}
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
