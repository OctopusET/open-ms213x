; SPDX-License-Identifier: GPL-2.0-only
; 144 MHz-safe paged SDRAM window primitives for external MS_DEMO_HOOKS builds
; (HOME CSEG, MS_NONBANKED):
;   _demo_sd_read1_asm  - double-primed single 32-bit SDRAM word read -> IDATA
;   _demo_sd_blit16_asm - 16-byte chunked XRAM -> SDRAM blit with page wrap
;   _demo_sd_fill_asm   - 32-bit word fill from IDATA -> SDRAM with page wrap
;
; Silicon laws enforced on every 32-bit word:
;   - ZERO XRAM accesses while REG_WIN_PAGE_HI (0xF058)[7] == 1 (stage in IDATA)
;   - Per-word EA=0 + SFR_8E=2 (CKCON=2) bracket
;   - Close 0xF058 = 0x00 after every 32-bit word before page bump

	.module sfr_win_asm

	ar0 = 0x00
	ar1 = 0x01
	ar2 = 0x02
	ar3 = 0x03
	ar4 = 0x04
	ar5 = 0x05
	ar6 = 0x06
	ar7 = 0x07

	_EA = 0x00AF

	.globl _demo_sd_buf
	.globl _demo_sd_pg_lo
	.globl _demo_sd_pg_hi
	.globl _demo_sd_src
	.globl _demo_sd_dst
	.globl _demo_sd_cnt

	.area CSEG    (CODE)

_demo_sd_read1_asm::
	push	ar0
	push	ar1
	push	ar4
	push	ar5
	push	ar6

	mov	dptr, #_demo_sd_dst
	movx	a, @dptr
	mov	r4, a
	inc	dptr
	movx	a, @dptr
	mov	r5, a

	mov	c, _EA
	clr	_EA
	push	0x8E
	mov	0x8E, #2
	mov	r1, #_demo_sd_pg_lo
	mov	a, @r1
	mov	dptr, #0xF057
	movx	@dptr, a
	mov	r1, #_demo_sd_pg_hi
	mov	a, @r1
	mov	dptr, #0xF058
	movx	@dptr, a

	mov	dpl, r4
	mov	dph, r5
	movx	a, @dptr
	mov	r6, #16
00011$:
	djnz	r6, 00011$
	movx	a, @dptr
	mov	r6, #10
00012$:
	djnz	r6, 00012$

	mov	r0, #_demo_sd_buf
	movx	a, @dptr
	inc	dptr
	mov	@r0, a
	inc	r0
	movx	a, @dptr
	inc	dptr
	mov	@r0, a
	inc	r0
	movx	a, @dptr
	inc	dptr
	mov	@r0, a
	inc	r0
	movx	a, @dptr
	mov	@r0, a

	mov	dptr, #0xF058
	clr	a
	movx	@dptr, a
	pop	0x8E
	mov	_EA, c

	pop	ar6
	pop	ar5
	pop	ar4
	pop	ar1
	pop	ar0
	ret

_demo_sd_blit16_asm::
	push	ar0
	push	ar1
	push	ar2
	push	ar3
	push	ar4
	push	ar5
	push	ar6
	push	ar7

	mov	dptr, #_demo_sd_src
	movx	a, @dptr
	mov	r2, a
	inc	dptr
	movx	a, @dptr
	mov	r3, a
	mov	dptr, #_demo_sd_dst
	movx	a, @dptr
	mov	r4, a
	inc	dptr
	movx	a, @dptr
	mov	r5, a
	mov	dptr, #_demo_sd_cnt
	movx	a, @dptr
	mov	r6, a

00021$:
	mov	dpl, r2
	mov	dph, r3
	mov	r0, #_demo_sd_buf
	mov	r7, #16
00022$:
	movx	a, @dptr
	inc	dptr
	mov	@r0, a
	inc	r0
	djnz	r7, 00022$
	mov	r2, dpl
	mov	r3, dph

	mov	r0, #_demo_sd_buf
	mov	r7, #4
00023$:
	mov	c, _EA
	clr	_EA
	push	0x8E
	mov	0x8E, #2
	mov	r1, #_demo_sd_pg_lo
	mov	a, @r1
	mov	dptr, #0xF057
	movx	@dptr, a
	mov	r1, #_demo_sd_pg_hi
	mov	a, @r1
	mov	dptr, #0xF058
	movx	@dptr, a

	mov	dpl, r4
	mov	dph, r5
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	r4, dpl
	mov	r5, dph

	mov	dptr, #0xF058
	clr	a
	movx	@dptr, a
	pop	0x8E
	mov	_EA, c

	mov	a, r5
	cjne	a, #0x90, 00024$
	mov	r5, #0x80
	mov	r1, #_demo_sd_pg_lo
	mov	a, @r1
	inc	a
	mov	@r1, a
	jnz	00024$
	mov	r1, #_demo_sd_pg_hi
	mov	a, @r1
	inc	a
	mov	@r1, a
00024$:
	djnz	r7, 00023$
	djnz	r6, 00021$

	pop	ar7
	pop	ar6
	pop	ar5
	pop	ar4
	pop	ar3
	pop	ar2
	pop	ar1
	pop	ar0
	ret

_demo_sd_fill_asm::
	push	ar0
	push	ar1
	push	ar4
	push	ar5
	push	ar6

	mov	dptr, #_demo_sd_dst
	movx	a, @dptr
	mov	r4, a
	inc	dptr
	movx	a, @dptr
	mov	r5, a
	mov	dptr, #_demo_sd_cnt
	movx	a, @dptr
	mov	r6, a

00031$:
	mov	r0, #_demo_sd_buf
	mov	c, _EA
	clr	_EA
	push	0x8E
	mov	0x8E, #2
	mov	r1, #_demo_sd_pg_lo
	mov	a, @r1
	mov	dptr, #0xF057
	movx	@dptr, a
	mov	r1, #_demo_sd_pg_hi
	mov	a, @r1
	mov	dptr, #0xF058
	movx	@dptr, a

	mov	dpl, r4
	mov	dph, r5
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	inc	r0
	movx	@dptr, a
	inc	dptr
	mov	a, @r0
	movx	@dptr, a
	inc	dptr
	mov	r4, dpl
	mov	r5, dph

	mov	dptr, #0xF058
	clr	a
	movx	@dptr, a
	pop	0x8E
	mov	_EA, c

	mov	a, r5
	cjne	a, #0x90, 00032$
	mov	r5, #0x80
	mov	r1, #_demo_sd_pg_lo
	mov	a, @r1
	inc	a
	mov	@r1, a
	jnz	00032$
	mov	r1, #_demo_sd_pg_hi
	mov	a, @r1
	inc	a
	mov	@r1, a
00032$:
	djnz	r6, 00031$

	mov	dptr, #_demo_sd_dst
	mov	a, r4
	movx	@dptr, a
	inc	dptr
	mov	a, r5
	movx	@dptr, a

	pop	ar6
	pop	ar5
	pop	ar4
	pop	ar1
	pop	ar0
	ret
