; SPDX-License-Identifier: GPL-2.0-only
; BANK1 SDRAM window primitives for S-series test pattern generator:
;   _tg_sdram_write_burst_asm - aligned 32-bit SDRAM burst writer (1..32 words)
;   _tg_sdram_read_word_asm   - aligned 32-bit SDRAM word reader -> _tg_rb[0..3]
;
; Resides in BANK1 (same bank as testgen.c, called via MS_SAMEBANK LCALL/RET).
; ZERO XRAM accesses while REG_WIN_PAGE_HI (0xF058)[7] == 1, EA=0 guarded.

	.module testgen_asm

	ar0 = 0x00
	ar1 = 0x01
	ar2 = 0x02
	ar3 = 0x03
	ar4 = 0x04
	ar5 = 0x05
	ar6 = 0x06
	ar7 = 0x07

	_EA = 0x00AF

	.globl _tg_sd
	.globl _tg_rb

	.area BANK1   (CODE)

; Pure-ASM aligned 32-bit SDRAM burst writer (1..32 words within one 4 KiB page).
_tg_sdram_write_burst_asm::
	push	ar0
	push	ar1
	push	ar2
	push	ar3
	push	ar4
	push	ar5
	push	ar6
	push	ar7
	push	b

	mov	dptr, #_tg_sd
	movx	a, @dptr
	mov	r0, a
	inc	dptr
	movx	a, @dptr
	mov	r1, a
	inc	dptr
	movx	a, @dptr
	mov	r2, a
	inc	dptr
	movx	a, @dptr
	mov	r3, a
	inc	dptr
	movx	a, @dptr
	anl	a, #0xFC
	mov	r4, a
	inc	dptr
	movx	a, @dptr
	anl	a, #0x0F
	add	a, #0x80
	mov	r5, a
	inc	dptr
	movx	a, @dptr
	mov	r6, a
	inc	dptr
	movx	a, @dptr
	mov	b, a
	inc	dptr
	movx	a, @dptr
	mov	r7, a

	mov	c, _EA
	push	psw
	clr	_EA

	mov	dptr, #0xF057
	mov	a, r6
	movx	@dptr, a
	inc	dptr
	mov	a, b
	movx	@dptr, a

	mov	dpl, r4
	mov	dph, r5
00010$:
	mov	a, r0
	movx	@dptr, a
	inc	dptr
	mov	a, r1
	movx	@dptr, a
	inc	dptr
	mov	a, r2
	movx	@dptr, a
	inc	dptr
	mov	a, r3
	movx	@dptr, a
	inc	dptr
	djnz	r7, 00010$

	mov	dptr, #0xF058
	clr	a
	movx	@dptr, a

	pop	psw
	mov	_EA, c

	pop	b
	pop	ar7
	pop	ar6
	pop	ar5
	pop	ar4
	pop	ar3
	pop	ar2
	pop	ar1
	pop	ar0
	ret

; Pure-ASM aligned 32-bit SDRAM word reader -> tg_rb[0..3].
_tg_sdram_read_word_asm::
	push	ar0
	push	ar1
	push	ar2
	push	ar3
	push	ar4
	push	ar5
	push	ar6
	push	b

	mov	dptr, #(_tg_sd + 4)
	movx	a, @dptr
	anl	a, #0xFC
	mov	r4, a
	inc	dptr
	movx	a, @dptr
	anl	a, #0x0F
	add	a, #0x80
	mov	r5, a
	inc	dptr
	movx	a, @dptr
	mov	r6, a
	inc	dptr
	movx	a, @dptr
	mov	b, a

	mov	c, _EA
	push	psw
	clr	_EA

	mov	dptr, #0xF057
	mov	a, r6
	movx	@dptr, a
	inc	dptr
	mov	a, b
	movx	@dptr, a

	mov	dpl, r4
	mov	dph, r5
	movx	a, @dptr
	mov	r0, a
	inc	dptr
	movx	a, @dptr
	mov	r1, a
	inc	dptr
	movx	a, @dptr
	mov	r2, a
	inc	dptr
	movx	a, @dptr
	mov	r3, a

	mov	dptr, #0xF058
	clr	a
	movx	@dptr, a

	pop	psw
	mov	_EA, c

	mov	dptr, #_tg_rb
	mov	a, r0
	movx	@dptr, a
	inc	dptr
	mov	a, r1
	movx	@dptr, a
	inc	dptr
	mov	a, r2
	movx	@dptr, a
	inc	dptr
	mov	a, r3
	movx	@dptr, a

	pop	b
	pop	ar6
	pop	ar5
	pop	ar4
	pop	ar3
	pop	ar2
	pop	ar1
	pop	ar0
	ret
