import { useStore_IsStartupDownloadSlow, useStore_StartupDownloadFailures } from "@store";
import { useStdoutToPython } from "@useStdoutToPython";

// The backend asks here when a model could not be downloaded at start-up, or takes long.
export const useStartupDownload = () => {
    const { currentStartupDownloadFailures, updateStartupDownloadFailures } = useStore_StartupDownloadFailures();
    const { currentIsStartupDownloadSlow, updateIsStartupDownloadSlow } = useStore_IsStartupDownloadSlow();
    const { asyncStdoutToPython } = useStdoutToPython();

    const answer = (endpoint) => {
        updateStartupDownloadFailures([]);
        updateIsStartupDownloadSlow(false);
        asyncStdoutToPython(endpoint);
    };

    return {
        currentStartupDownloadFailures,
        updateStartupDownloadFailures,
        currentIsStartupDownloadSlow,
        updateIsStartupDownloadSlow,
        retryStartupDownload: () => answer("/run/retry_startup_download"),
        openWithoutModels: () => answer("/run/open_without_models"),
    };
};
