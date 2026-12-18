import { useStore_AvailableReleases } from "@store";
import { useStdoutToPython } from "@useStdoutToPython";

export const useAvailableReleases = () => {
    const { asyncStdoutToPython } = useStdoutToPython();
    const { currentAvailableReleases, updateAvailableReleases, pendingAvailableReleases, errorAvailableReleases } = useStore_AvailableReleases();

    const getAvailableReleases = () => {
        pendingAvailableReleases();
        asyncStdoutToPython("/get/data/available_releases");
    };

    const updateAvailableReleasesFromBackend = (payload) => {
        // バックエンドは取得に失敗すると null を返す (空配列は「存在しない」)
        if (Array.isArray(payload)) updateAvailableReleases(payload);
        else errorAvailableReleases();
    };

    return {
        currentAvailableReleases,
        getAvailableReleases,
        updateAvailableReleasesFromBackend,
    };
};
