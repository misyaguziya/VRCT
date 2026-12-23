import { useStore_StartupDownloadFailures } from "@store";
import { useStdoutToPython } from "@useStdoutToPython";

// The backend asks here when a model could not be downloaded at start-up.
export const useStartupDownload = () => {
    const { currentStartupDownloadFailures, updateStartupDownloadFailures } = useStore_StartupDownloadFailures();
    const { asyncStdoutToPython } = useStdoutToPython();

    const answer = (endpoint) => {
        updateStartupDownloadFailures([]);
        asyncStdoutToPython(endpoint);
    };

    return {
        currentStartupDownloadFailures,
        updateStartupDownloadFailures,
        retryStartupDownload: () => answer("/run/retry_startup_download"),
        openWithoutModels: () => answer("/run/open_without_models"),
    };
};
