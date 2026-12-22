import { useStdoutToPython } from "@useStdoutToPython";

export const useUpdateSoftware = () => {
    const { asyncStdoutToPython } = useStdoutToPython();
    const updateSoftware = targetVersion => {
        asyncStdoutToPython("/run/update_software", targetVersion);
        return true;
    };

    return { updateSoftware };
};
