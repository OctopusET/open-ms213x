/* SPDX-License-Identifier: GPL-2.0-only */
#ifndef SPI_H
#define SPI_H

#include <stdint.h>
#include "config.h"

extern __xdata uint8_t  spi_ahi;
extern __xdata uint16_t spi_alo;
#if MS_DEMO_HOOKS && MS_DEMO_SPI_ISR_GEN
extern volatile __xdata uint8_t spi_isr_gen;
#endif

void spi_init(void) MS_NONBANKED;
void spi_ensure_ready(void) MS_NONBANKED;
uint8_t spi_xfer_byte(uint8_t tx) MS_NONBANKED;
void spi_cmd_addr(uint8_t op) MS_NONBANKED;
void spi_erase_cmd_wait(uint8_t op) MS_NONBANKED;
void spi_set_addr24(uint8_t a2, uint16_t a10) MS_NONBANKED;
void spi_read_cur(uint16_t len, __xdata uint8_t *dst) MS_NONBANKED;
void spi_read(uint32_t addr, uint16_t len, __xdata uint8_t *dst) MS_NONBANKED;
void spi_read_to_dma(uint16_t len, uint8_t report_id) MS_NONBANKED;
void spi_write_cur(uint16_t len, const __xdata uint8_t *src) MS_NONBANKED;
uint8_t spi_erase_sector_cur(void) MS_NONBANKED;
uint8_t spi_erase_4k_only(uint32_t addr);
uint8_t spi_erase_fw_region(void) MS_NONBANKED;
uint32_t spi_flash_size_bytes(void) MS_NONBANKED;
#if !MS_BANKED && MS_ENABLE_SPI_UID
uint8_t spi_read_uid(__xdata uint8_t *dst) MS_NONBANKED;
#endif

#endif /* SPI_H */
