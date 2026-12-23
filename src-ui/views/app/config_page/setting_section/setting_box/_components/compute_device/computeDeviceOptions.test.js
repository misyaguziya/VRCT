import test from "node:test";
import assert from "node:assert/strict";
import { buildComputeDeviceOptions } from "./computeDeviceOptions.js";

test("a saved Vulkan device is still selected and displayed as GPU", () => {
    const savedDevice = { device: "vulkan", device_index: 0, device_name: "Vulkan" };
    const devices = {
        0: { device: "cpu", device_index: 0, device_name: "CPU", compute_types: ["auto"] },
        1: { ...savedDevice, compute_types: ["auto"] },
    };

    const { device_labels, selected_device_id, compute_type_labels } =
        buildComputeDeviceOptions(devices, savedDevice, key => key);

    assert.deepEqual(device_labels, { 0: "CPU", 1: "GPU" });
    assert.equal(selected_device_id, 1);
    assert.ok(compute_type_labels.auto);
    assert.equal(devices[1].device_name, "Vulkan");
});
