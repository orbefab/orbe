; An SPI master in mode 0 at fosc/4 with PB2 as a MAX7219's LOAD, which the firmware raises
; while a byte still shifts, then holds. Data-space addresses, DS40002061B Table 31-1, SPCR
; and SPSR bits, section 19.5.
#define DDRB 0x24
#define PORTB 0x25
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; LOAD, PB2, high
ldi r16,0x2C            ; PB2 LOAD, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
cbi IO(PORTB),2
ldi r16,0x0C
out IO(SPDR),r16
sbi IO(PORTB),2         ; LOAD rises 2 cycles into the byte's 16
1: rjmp 1b
