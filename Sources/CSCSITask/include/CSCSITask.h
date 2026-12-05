#pragma once
#include <stdint.h>
#include <stddef.h>

/// Thin C wrapper around IOKit's SCSITaskLib (SCSITaskDeviceInterface), the same API the
/// original FlexColor used (CHWInterfaceSCSITaskMac). With ASFireWire installed, FireWire
/// SBP-2 scanners surface here; SCSI-parallel scanners on a supported HBA do too.

typedef struct fc_scsi_device fc_scsi_device;

typedef struct {
    uint64_t registry_id;
    uint8_t peripheral_type;
    char vendor[9];
    char product[17];
    char revision[5];
} fc_scsi_device_info;

typedef enum { FC_DIR_NONE = 0, FC_DIR_IN = 1, FC_DIR_OUT = 2 } fc_scsi_direction;

typedef struct {
    int32_t io_return;        // IOReturn of the transport
    uint8_t task_status;      // SCSI status byte (0 = GOOD, 2 = CHECK CONDITION, 8 = BUSY)
    uint8_t service_response; // SCSIServiceResponse
    uint64_t transferred;     // bytes actually moved
    uint8_t sense[32];        // autosense data when task_status == 2
} fc_scsi_result;

/// Enumerate every SCSI LUN that exposes a SCSITaskUserClient. Returns count written.
int fc_scsi_enumerate(fc_scsi_device_info *out, int max);

/// Open by registry id and take exclusive access. NULL on failure (err set to IOReturn).
fc_scsi_device *fc_scsi_open(uint64_t registry_id, int32_t *err);
void fc_scsi_close(fc_scsi_device *dev);

/// Execute one CDB synchronously.
int32_t fc_scsi_execute(fc_scsi_device *dev, const uint8_t *cdb, uint8_t cdb_len,
                        void *buffer, uint64_t length, fc_scsi_direction dir,
                        uint32_t timeout_ms, fc_scsi_result *result);
