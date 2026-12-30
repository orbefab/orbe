; An SPI master in mode 0 at fosc/2 asks a card the same question without a pause, as a card
; reader's library does. It clocks ten bytes with CS, PB2, high, then sends CMD0 and reads the
; answer, over and over, with CS high for a few cycles between. Each question carries its count.
; Every 32nd sends the sum of the answers on TXD at 2 Mbaud. While PD2, on its pull-up, reads
; low, each question toggles PB0.
; Data-space addresses, DS40002061B Table 31-1, SPCR and SPSR bits, section 19.5, and UCSR0A to
; UCSR0C bits, section 20.11.
#define PINB 0x23
#define DDRB 0x24
#define PORTB 0x25
#define PIND 0x29
#define PORTD 0x2B
#define SPCR 0x4C
#define SPSR 0x4D
#define SPDR 0x4E
#define UCSR0A 0xC0
#define UCSR0B 0xC1
#define UCSR0C 0xC2
#define UBRR0L 0xC4
#define UBRR0H 0xC5
#define UDR0 0xC6
#define IO(x) ((x) - 0x20)
.section .text
.global main
main:
sbi IO(PORTB),2         ; CS, PB2, high
sbi IO(PORTD),2         ; PD2's pull-up
ldi r16,0x2F            ; PB0, CS, PB3 MOSI and PB5 SCK out
out IO(DDRB),r16
ldi r16,0x02            ; U2X0
sts UCSR0A,r16
ldi r16,0x06            ; UCSZ 8-bit, no parity, 1 stop
sts UCSR0C,r16
ldi r16,0
sts UBRR0H,r16
sts UBRR0L,r16
ldi r16,0x08            ; TXEN0
sts UCSR0B,r16
ldi r16,0x50            ; SPE and MSTR
out IO(SPCR),r16
ldi r16,0x01            ; SPI2X
out IO(SPSR),r16
ldi r18,0               ; the count
ldi r19,0               ; the sum
ldi r20,10
1: ldi r16,0xFF
rcall xfer
dec r20
brne 1b
ask:
cbi IO(PORTB),2
ldi r16,0x40
rcall xfer
ldi r16,0x00
rcall xfer
rcall xfer
rcall xfer
rcall xfer
ldi r16,0x95
rcall xfer
mov r16,r18
ori r16,0x80            ; no start bit
rcall xfer
ldi r16,0xFF
rcall xfer
in r17,IO(SPDR)
add r19,r17
sbi IO(PORTB),2
inc r18
mov r17,r18
andi r17,0x1F
brne 1f
sts UDR0,r19
1: sbis IO(PIND),2
sbi IO(PINB),0
rjmp ask
; Sends r16.
xfer:
out IO(SPDR),r16
1: in r17,IO(SPSR)
sbrs r17,7
rjmp 1b
ret
