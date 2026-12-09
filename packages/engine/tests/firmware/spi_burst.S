; An SPI master in mode 0 at fosc/2 writes to a display with PB2 as CS and PB1 as DC, as a
; display library does: the column command 0x2A with DC low and four bytes with DC high, then
; the memory write 0x2C and six pixel bytes, with CS raised after each. It then raises PB0 and
; holds. Data-space addresses, DS40002061B Table 31-1, and SPCR and SPSR bits, section 19.5.
#define DDRB 0x24
#define PORTB 0x25
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; CS, PB2, high
ldi r16,0x2F            ; PB0 done, PB1 DC, PB2 CS, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
ldi r16,0x01            ; SPI2X
out IO(SPSR),r16
ldi r16,0x2A
rcall command
ldi r16,0x00
rcall xfer
ldi r16,0x10
rcall xfer
ldi r16,0x00
rcall xfer
ldi r16,0x20
rcall xfer
sbi IO(PORTB),2
ldi r16,0x2C
rcall command
ldi r16,0xF8
rcall xfer
ldi r16,0x00
rcall xfer
ldi r16,0x07
rcall xfer
ldi r16,0xE0
rcall xfer
ldi r16,0x00
rcall xfer
ldi r16,0x1F
rcall xfer
sbi IO(PORTB),2
sbi IO(PORTB),0
1: rjmp 1b
; CS low, then r16 with DC low, then DC high.
command:
cbi IO(PORTB),2
cbi IO(PORTB),1
rcall xfer
sbi IO(PORTB),1
ret
; Sends r16.
xfer:
out IO(SPDR),r16
1: in r17,IO(SPSR)
sbrs r17,7
rjmp 1b
ret
