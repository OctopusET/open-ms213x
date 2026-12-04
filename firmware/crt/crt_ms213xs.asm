; SPDX-License-Identifier: GPL-2.0-only
;--------------------------------------------------------------------------
;  crt_ms213xs.asm - DPTR-only XDATA startup + SFR 0xFF banking for
;  MacroSilicon MS2130S / MS2131S (SDCC 4.6.0 -mmcs51 --model-huge).
;
;  Invariants:
;    1. 0 MOVX @Ri, 0 __XPAGE, 0 writes to P2 (0xA0).
;    2. __ms213xs_bank_init sits in GSINIT1 (after GSINIT0 SP init).
;    3. Variant B shadow-first trampolines in HOME (< 0x8000):
;         forward: write __bank_shadow BEFORE CODEBANK (SFR 0xFF)
;         return:  pop __bank_shadow BEFORE restoring CODEBANK
;    4. sdcc_atomic_maybe_rollback:: reti in HOME (< 0x8000).
;--------------------------------------------------------------------------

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

sdcc_atomic_maybe_rollback::
	reti
