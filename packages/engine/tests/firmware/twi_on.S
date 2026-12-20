; Turns the TWI on with TWEN, so it drives PC4 and PC5, and starts no transfer. Data-space
; addresses, DS40002061B Table 31-1.
#define TWCR 0xBC
.section .text
.global main
main:
ldi r16,0x04            ; TWEN
sts TWCR,r16
1: rjmp 1b
