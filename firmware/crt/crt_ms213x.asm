; SPDX-License-Identifier: GPL-2.0-only
;--------------------------------------------------------------------------
;  crt_ms213x.asm - DPTR-only XDATA startup for MS213x (SDCC 4.6.0 mcs51)
;
;  Overrides stock crtxinit.asm (__mcs51_genXINIT) and crtxclear.asm
;  (__mcs51_genXRAMCLEAR) from mcs51.lib:
;    - Copies XINIT (CODE) -> XISEG (XDATA) using DPTR only (no MOVX @Ri).
;    - Zeroes only linker-owned XSEG [s_XSEG, s_XSEG + l_XSEG) via DPTR.
;    - Never references __XPAGE (so crtpagesfr.rel is never linked) and
;      never touches P2 (0xA0, SPI CS# / mode strap).
;    - Preserves X:0x1FD0..0x1FFF (boot header mirror) and X:0x7F02
;      (REENUM_FLAG) when linked with --xram-loc 0x0000 --xram-size 0x1F00.
;--------------------------------------------------------------------------

	.module crt_ms213x

	DPL = 0x82
	DPH = 0x83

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

	.area CSEG    (CODE)

; SDCC 4.6.0 still emits `ljmp sdcc_atomic_maybe_rollback` for ISRs with calls
; under --norestartseqatomics; override with bare reti to avoid mcs51.lib pull.
sdcc_atomic_maybe_rollback::
	reti
