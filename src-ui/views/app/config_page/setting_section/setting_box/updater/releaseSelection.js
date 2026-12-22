export function canInstallRelease(targetVersion, filteredReleases) {
    return typeof targetVersion === "string" && targetVersion.length > 0
        && filteredReleases.some((release) => release.version === targetVersion);
}
