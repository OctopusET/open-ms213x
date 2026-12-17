; SPDX-License-Identifier: GPL-2.0-only
; DPTR-only XDATA startup and SFR 0xFF banking for MS2130S/MS2131S (--model-huge).
;
; Derived from SDCC MCS51 runtime (crtxinit.asm, crtxclear.asm, crtbank.asm):
;   Copyright (C) 2004, Erik Petrich (crtxinit.asm, crtxclear.asm)
;   Copyright (C) 2005, Maarten Brock (crtbank.asm)
;   (Upstream GPL-2.0-or-later with linking exception)
; Modified 2026 by libre213x contributors for MS213xS DPTR-only XDATA init
; and write-only SFR 0xFF banking: zero MOVX @Ri / __XPAGE / P2 writes;
; shadow-first trampolines in HOME (< 0x8000) update __bank_shadow before
; write-only CODEBANK (SFR 0xFF) so ISRs restore cleanly.

	.module crt_ms213xs

	DPL      = 0x82
	DPH      = 0x83
	CODEBANK = 0x00FF		; MS213xS code bank select, write-only

	.area HOME    (CODE)
	.area GSINIT0 (CODE)
	.area GSINIT1 (CODE)
	.area GSINIT2 (CODE)
	.area GSINIT3 (CODE)
	.area GSINIT4 (CODE)
	.area GSINIT5 (CODE)
	.area GSINIT  (CODE)
	.area GSFINAL (CODE)
	.area CSEG    (CODE)
	.area CONST   (CODE)
	.area XINIT   (CODE)
	.area COLD_RST (CODE)
	.area BANK0   (CODE)
	.area BANK0_CONST (CODE)
	.area BANK1   (CODE)
	.area BANK1_CONST (CODE)

	.globl s_XINIT
	.globl l_XINIT
	.globl s_XISEG
	.globl s_XSEG
	.globl l_XSEG

	.area DSEG    (DATA)
__bank_shadow::
	.ds	1			; mirror of write-only SFR 0xFF

	.area GSINIT1 (CODE)
__ms213xs_bank_init::
	mov	__bank_shadow,#0
	mov	CODEBANK,#0

	.area GSINIT3 (CODE)

__mcs51_genXINIT::
	mov	r0,#l_XINIT
	mov	a,r0
	orl	a,#(l_XINIT >> 8)
	jz	00002$
	mov	r1,#((l_XINIT + 255) >> 8)
	mov	r2,#s_XINIT
	mov	r3,#(s_XINIT >> 8)
	mov	r4,#s_XISEG
	mov	r5,#(s_XISEG >> 8)
00001$:
	mov	DPL,r2
	mov	DPH,r3
	clr	a
	movc	a,@a+dptr
	inc	dptr
	mov	r2,DPL
	mov	r3,DPH
	mov	DPL,r4
	mov	DPH,r5
	movx	@dptr,a
	inc	dptr
	mov	r4,DPL
	mov	r5,DPH
	djnz	r0,00001$
	djnz	r1,00001$
00002$:

	.area GSINIT4 (CODE)

__mcs51_genXRAMCLEAR::
	mov	r0,#l_XSEG
	mov	a,r0
	orl	a,#(l_XSEG >> 8)
	jz	00004$
	mov	r1,#((l_XSEG + 255) >> 8)
	mov	dptr,#s_XSEG
	clr	a
00003$:
	movx	@dptr,a
	inc	dptr
	djnz	r0,00003$
	djnz	r1,00003$
00004$:

	.area HOME    (CODE)

__sdcc_banked_call::
	push	__bank_shadow
	xch	a,r0
	push	acc
	mov	a,r1
	push	acc
	mov	a,r2
	anl	a,#0x03
	mov	__bank_shadow,a		; shadow FIRST (ISR invariant)
	mov	CODEBANK,a		; hardware SFR 0xFF SECOND
	xch	a,r0
	ret

__sdcc_banked_ret::
	pop	__bank_shadow		; shadow FIRST (ISR invariant)
	mov	CODEBANK,__bank_shadow	; MOV direct,direct (85 <sh> FF)
	ret

_crt_bank0_select::
	mov	__bank_shadow,#0
	mov	CODEBANK,#0
	ret

sdcc_atomic_maybe_rollback::
	reti

	.area COLD_RST (CODE)

; Placed after XINIT (high HOME >= 0x6000, < 0x7FD0) so SFR 0xFA = 0
; never remaps the low Mask ROM window over the running PC before SFR 0xFE = 1.
_crt_cold_reset_handoff::
	mov	0x00FC,#0x00		; CPU_CLK_SFR = 0 (24 MHz XTAL)
	nop
	nop
	nop
	nop
	mov	0x00FA,#0x00		; SFR_FA = 0 (Mask ROM at 0x0000..)
	mov	0x00FE,#0x01		; SFR_FE = 1 (cold reset into Mask ROM)
00005$:
	nop
	sjmp	00005$
