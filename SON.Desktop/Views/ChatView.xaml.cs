// SON.Desktop/Views/ChatView.xaml.cs
//
// Architectural role in SON.Desktop:
//   - Code-behind for the Chat workspace view, kept minimal in accordance with MVVM.
//   - Handles UI-only behaviors that require direct visual tree access: auto-scrolling on new messages,
//     forwarding conversation ListBox selection changes, and Enter-to-send (with Shift+Enter for newlines).
using System.Collections.Specialized;
using System.Windows.Controls;
using System.Windows.Input;
using SON.Desktop.Models;
using SON.Desktop.ViewModels;

namespace SON.Desktop.Views
{
    /// <summary>
    /// Chat workspace view providing auto-scroll, conversation selection bridging, and Enter-to-send handling.
    /// </summary>
    public partial class ChatView : UserControl
    {
        /// <summary>
        /// Initializes the chat view and tracks DataContext swaps to manage collection event subscriptions.
        /// </summary>
        public ChatView()
        {
            InitializeComponent();
            DataContextChanged += OnDataContextChanged;
        }

        /// <summary>
        /// Re-subscribes to <see cref="ChatViewModel.Messages"/> collection changes whenever the ViewModel changes.
        /// </summary>
        private void OnDataContextChanged(object sender, System.Windows.DependencyPropertyChangedEventArgs e)
        {
            if (e.OldValue is ChatViewModel oldVm)
            {
                oldVm.Messages.CollectionChanged -= OnMessagesChanged;
            }
            if (e.NewValue is ChatViewModel vm)
            {
                vm.Messages.CollectionChanged += OnMessagesChanged;
            }
        }

        /// <summary>
        /// Smoothly scrolls the transcript to the bottom on the UI dispatcher when new messages arrive.
        /// </summary>
        private void OnMessagesChanged(object? sender, NotifyCollectionChangedEventArgs e)
        {
            if (e.Action == NotifyCollectionChangedAction.Add)
            {
                Dispatcher.InvokeAsync(() =>
                {
                    if (MessagesItemsControl.Template?.FindName("PART_MessagesScrollViewer", MessagesItemsControl) is ScrollViewer sv)
                    {
                        sv.ScrollToEnd();
                    }
                });
            }
        }

        /// <summary>
        /// Forwards sidebar thread selection to <see cref="ChatViewModel.SelectConversation"/> without feedback loops.
        /// </summary>
        private void ConversationList_SelectionChanged(object sender, SelectionChangedEventArgs e)
        {
            if (DataContext is ChatViewModel vm &&
                sender is ListBox lb &&
                lb.SelectedItem is ConversationThread thread &&
                !ReferenceEquals(thread, vm.ActiveConversation))
            {
                vm.SelectConversation(thread);
            }
        }

        /// <summary>
        /// Sends the composed prompt on Enter; Shift+Enter preserves multiline input.
        /// </summary>
        private void InputBox_PreviewKeyDown(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter && !Keyboard.Modifiers.HasFlag(ModifierKeys.Shift))
            {
                e.Handled = true;
                if (DataContext is ChatViewModel vm && vm.SendMessageCommand.CanExecute(null))
                {
                    vm.SendMessageCommand.Execute(null);
                }
            }
        }
    }
}
