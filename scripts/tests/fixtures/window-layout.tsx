import "../../../web/demo-src/lang-from-query";
import "../../../web/demo-src/ui-state-demo";
import { StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { AppLayout } from "../../../src/layouts/AppLayout";
import TodayPage from "../../../src/pages/Today/TodayPage";
import { SettingsProvider } from "../../../src/state/settings";
import { UpdaterProvider } from "../../../src/state/updater";
import { CategoriesProvider } from "../../../src/state/categories";
import { SuperCategoriesProvider } from "../../../src/state/superCategories";
import { DeviceFilterProvider } from "../../../src/state/deviceFilter";
import { applyTheme, type AppTheme } from "../../../src/lib/theme";
import { ensureInitialLocale } from "../../../web/demo-src/i18n-demo";
import { routeChunks } from "../../../web/demo-src/routeChunks";
import { getCurrentWindow } from "../../../web/demo-src/tauri/api-window";
import "../../../src/styles/global.css";

// Keep the actual components and demo data; only native window behavior is controlled here.
const appWindow = getCurrentWindow();
const listeners = new Set<(event: unknown) => void>();
const pendingReads: Array<(value: boolean) => void> = [];
const pendingSubscriptions: Array<() => void> = [];
let maximized = false;
let deferRead = false;
let deferSubscriptions = false;
let toggleCalls = 0;

function resize(value: boolean) {
  maximized = value;
  listeners.forEach((handler) => handler({ payload: { width: innerWidth, height: innerHeight } }));
}

appWindow.isMaximized = async () => {
  if (!deferRead) return maximized;
  deferRead = false;
  return new Promise<boolean>((resolve) => pendingReads.push(resolve));
};
appWindow.toggleMaximize = async () => {
  toggleCalls++;
  resize(!maximized);
};
appWindow.onResized = async (handler) => {
  const subscribe = () => {
    listeners.add(handler);
    return () => {
      listeners.delete(handler);
    };
  };
  if (!deferSubscriptions) return subscribe();
  return new Promise<() => void>((resolve) => {
    pendingSubscriptions.push(() => resolve(subscribe()));
  });
};

const Week = routeChunks.week.Component;
const Month = routeChunks.month.Component;
const History = routeChunks.history.Component;
const HistoryStats = routeChunks.historyStats.Component;
const Categories = routeChunks.categories.Component;
const CategoryList = routeChunks.categoriesList.Component;
const Devices = routeChunks.devices.Component;
const Settings = routeChunks.settings.Component;
const GeneralSettings = routeChunks.settingsGeneral.Component;
const Summary = routeChunks.aiSummary.Component;
const DailySummary = routeChunks.aiDaily.Component;
const AISettings = routeChunks.aiSettings.Component;
const Models = routeChunks.aiModels.Component;
const Chat = routeChunks.chat.Component;

function Fixture() {
  return (
    <MemoryRouter initialEntries={[new URLSearchParams(location.search).get("route") || "/"]}>
      <SettingsProvider>
        <UpdaterProvider>
          <CategoriesProvider>
            <SuperCategoriesProvider>
              <DeviceFilterProvider>
                <Suspense fallback={null}>
                  <Routes>
                    <Route element={<AppLayout />}>
                      <Route path="/" element={<TodayPage />} />
                      <Route path="/week" element={<Week />} />
                      <Route path="/month" element={<Month />} />
                      <Route path="/history" element={<History />}>
                        <Route index element={<HistoryStats />} />
                      </Route>
                      <Route path="/categories" element={<Categories />}>
                        <Route index element={<CategoryList />} />
                      </Route>
                      <Route path="/devices" element={<Devices />} />
                      <Route path="/settings" element={<Settings />}>
                        <Route index element={<GeneralSettings />} />
                      </Route>
                      <Route path="/ai" element={<Summary />}>
                        <Route index element={<DailySummary />} />
                      </Route>
                      <Route path="/ai/settings" element={<AISettings />}>
                        <Route index element={<Models />} />
                      </Route>
                      <Route path="/chat" element={<Chat />} />
                    </Route>
                  </Routes>
                </Suspense>
              </DeviceFilterProvider>
            </SuperCategoriesProvider>
          </CategoriesProvider>
        </UpdaterProvider>
      </SettingsProvider>
    </MemoryRouter>
  );
}

const root = createRoot(document.getElementById("root")!);
const controls = {
  resize,
  theme: (theme: AppTheme) => applyTheme(theme),
  listenerCount: () => listeners.size,
  toggleCount: () => toggleCalls,
  deferNextRead: () => {
    deferRead = true;
  },
  resolveRead: (value: boolean) => pendingReads.shift()?.(value),
  pendingReadCount: () => pendingReads.length,
  deferSubscriptions: () => {
    deferSubscriptions = true;
  },
  pendingSubscriptionCount: () => pendingSubscriptions.length,
  flushSubscriptions: () => {
    deferSubscriptions = false;
    pendingSubscriptions.splice(0).forEach((subscribe) => subscribe());
  },
  mount: () =>
    root.render(
      <StrictMode>
        <Fixture />
      </StrictMode>,
    ),
  unmount: () => root.render(null),
};

declare global {
  interface Window {
    windowLayoutTest: typeof controls;
  }
}

document.body.dataset.platform = "windows";
document.documentElement.lang = new URLSearchParams(location.search).get("lang") || "en";
applyTheme("minimal");
void ensureInitialLocale().then(() => {
  window.windowLayoutTest = controls;
  controls.mount();
});
